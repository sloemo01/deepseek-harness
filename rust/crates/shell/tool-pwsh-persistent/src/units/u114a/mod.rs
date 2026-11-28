use dsh_fs_fs::units::u113a::tool_facade::ToolError;
use dsh_shell_tool_bash_persistent::units::u113a::{BashOptions, Dialect, PersistentBash};
use dsh_terminal_terminal::units::u114b::{OwnerId, TerminalService};
use std::{num::NonZeroUsize, time::Duration};

pub struct PwshOptions {
    pub backend: String,
    pub timeout: Duration,
    pub max_output_chars: NonZeroUsize,
    pub description: String,
}

impl Default for PwshOptions {
    fn default() -> Self {
        let BashOptions {
            backend,
            timeout,
            max_output_chars,
            ..
        } = BashOptions::default();
        Self { backend, timeout, max_output_chars,
            description: "Run commands in a persistent PowerShell shell. State, including the current directory and exported environment variables, persists across calls for this agent.".into() }
    }
}

pub fn persistent_pwsh(
    terminals: TerminalService,
    owner: OwnerId,
    options: PwshOptions,
) -> Result<PersistentBash, ToolError> {
    if options.backend.trim().is_empty() {
        return Err(ToolError::invalid_args(
            "tool-pwsh-persistent: backendType must be non-empty",
        ));
    }
    if options.timeout.is_zero() {
        return Err(ToolError::invalid_args(
            "tool-pwsh-persistent: timeoutMs must be a positive safe integer",
        ));
    }
    if options.description.trim().is_empty() {
        return Err(ToolError::invalid_args(
            "tool-pwsh-persistent: description must be non-empty",
        ));
    }
    PersistentBash::with_dialect(
        terminals,
        owner,
        BashOptions {
            backend: options.backend,
            timeout: options.timeout,
            max_output_chars: options.max_output_chars,
            description: options.description,
        },
        Dialect::PowerShell,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_fs_fs::units::u113a::tool_facade::Tool;
    #[test]
    fn defines_powershell_tool_and_rejects_missing_description() {
        let create =
            |options| persistent_pwsh(TerminalService::default(), OwnerId("agent".into()), options);
        let tool = create(PwshOptions::default()).unwrap();
        let schema = tool.schema();
        assert_eq!(schema.name, "pwsh");
        assert_eq!(
            schema.description,
            "Run commands in a persistent PowerShell shell. State, including the current directory and exported environment variables, persists across calls for this agent."
        );
        assert!(
            schema.input_schema["properties"]["command"]["description"]
                .as_str()
                .unwrap()
                .contains("PowerShell")
        );
        assert_eq!(
            tool.output_schema(),
            dsh_prelude::serde_json::json!({"type":"string"})
        );
        assert_eq!(
            create(PwshOptions {
                description: String::new(),
                ..Default::default()
            })
            .err()
            .unwrap()
            .message,
            "tool-pwsh-persistent: description must be non-empty"
        );
    }

    #[test]
    fn rejects_invalid_backend_and_timeout_with_oracle_messages() {
        let create =
            |options| persistent_pwsh(TerminalService::default(), OwnerId("agent".into()), options);
        assert_eq!(
            create(PwshOptions {
                backend: "  ".into(),
                ..Default::default()
            })
            .err()
            .unwrap()
            .message,
            "tool-pwsh-persistent: backendType must be non-empty"
        );
        assert_eq!(
            create(PwshOptions {
                timeout: Duration::ZERO,
                ..Default::default()
            })
            .err()
            .unwrap()
            .message,
            "tool-pwsh-persistent: timeoutMs must be a positive safe integer"
        );
    }

    #[test]
    fn defaults_match_oracle_config() {
        let options = PwshOptions::default();
        assert_eq!(options.backend, "shell");
        assert_eq!(options.timeout, Duration::from_millis(300_000));
        assert_eq!(options.max_output_chars.get(), 16_000);
    }

    #[test]
    fn present_call_renders_terminal_card_with_command_title() {
        use dsh_shell_tool_bash_persistent::units::u113a::PersistentBash;
        assert_eq!(
            PersistentBash::present_call(
                &dsh_prelude::serde_json::json!({"command":"Get-ChildItem"})
            )
            .unwrap(),
            dsh_prelude::serde_json::json!({"card":"terminal","title":"Get-ChildItem"})
        );
    }
}
