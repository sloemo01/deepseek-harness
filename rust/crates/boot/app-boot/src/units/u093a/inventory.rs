//! Explicit composition and compatibility inventory for shipped profiles.
//!
//! The inventory is deliberately data-only and static: lookup adds no heap
//! allocation, network access, package inspection, or background work to boot.
//! Rows enter this list only as an intentional compatibility admission. A
//! first-party row absent from both the native factory registry and this list
//! fails closed instead of silently reaching Node.

use crate::units::u093a::Composition;
use dsh_vendor_loader::units::u101b::Registry;

/// One exact module name admitted to the legacy JavaScript boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyAdmission {
    pub name: &'static str,
    pub reason: &'static str,
}

/// Exact legacy admissions covering rows present in shipped composition data.
/// Linear lookup over this small static table is allocation-free and bounded.
pub const EXPLICIT_LEGACY_ADMISSIONS: &[LegacyAdmission] = &[
    LegacyAdmission {
        name: "@deepseek-ai/cordis-plugin-timer",
        reason: "third-party Cordis timer package; retained at the compatibility boundary until a native timer service exists",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-acp",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-action-cards",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-agent",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-agent-default-model",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-agent-instructions",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-agent-loop",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-agent-team",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-gateway",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-job-controller",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-remote-access",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-remotes",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-session-controller",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-settings-controller",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-terminal-controller",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-workspace-controller",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-api-workspace-files",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-attachment-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-authorization",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-bash-sandbox",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-cli-account",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-connection",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-file-upload",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-hmr",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-locale",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-modules",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-product-analytics",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-remote-connection",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-resources",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-shortcuts",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-account-notifications",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-action-cards",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-agent-preset",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-agent-team",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-approval",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-attachment",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-brand-official",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-chat",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-commands",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-connector-account",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-context-menu",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-conversation",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-cordis",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-creation-recommendations",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-deliverables",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-entry-customization",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-file-actions",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-file-drag",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-goal",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-input-trigger",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-jobs",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-layout",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-message-feedback",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-model-selection",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-open-in-app",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-permission-presets",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-plan",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-plugin-manager",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-plugin-recommendations",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-reference",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-renderer",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-schedule",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-secret-mask",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-session",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-session-panel",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-session-status",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-account",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-agent-loop",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-general",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-models",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-session-log",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-shell",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-subagent",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-settings-web-search",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-shortcuts",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar-browser",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar-documentpreview",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar-files",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar-right",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-sidebar-terminal",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-skill",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-subagent",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-theme",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-tool",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-trajectory",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-user-questions",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-workflow-run",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-client-ui-workspace",
        reason: "web client module compatibility admission pending native frontend composition",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-command-compact",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-command-feedback",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-command-goal",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-commands",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-compaction-basic",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-compaction-image-offload",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-compaction-tool-result-pruner",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-config-editor",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-cordis-client-runner",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-cordis-host-runner",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-creation-recommendations",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-credentials-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-deepseek-account",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-deepseek-auth",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-deepseek-llm-api-extensions",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-deliverable-file-references",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-file-reference-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-fs-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-fs-observation-policy",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-fs-sandbox",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-goal",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-goal-round-driver",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-harness-dev-context",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-headless",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-headless/startup",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-hmr",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-authentication-token",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-directory-picker-auto",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-open-in-app",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-plugin-inventory",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-product-telemetry-otel",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-host-webserver",
        reason: "host integration compatibility admission pending its owning migration unit",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-jobs-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-llm-deepseek-account",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-llm-deepseek-api-key",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-llm-pi-ai",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-llm-retry",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-mcp-account",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-mcp-manager",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-mcp-resources",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-message-feedback",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-message-quotes",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-office-kit",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-otel",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-permission-presets",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plan-mode",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plugin-manager",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plugin-manager/tools",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plugin-market/tools",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plugin-package-inventory-deepseek",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-plugin-recommendations",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-ptc-runtime-node",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-pwsh-sandbox",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-repeat-tool-reminder",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-sandbox-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-sandbox-policy",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-schedule",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-sdk-jsonrpc-server",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-log-deepseek",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-log-export",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-projection",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-projection-cache",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-query-sqlite",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-reference",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-stats",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-title",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-session-title-first-prompt-llm",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-settings",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-shell-env",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-skill",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-skill-filesystem",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-skill-office",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-spill-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-spill-policy",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-storage",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-storage-domain",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-storage-json",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-subagent",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-subagent-fork-in-process",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-subagent-spawn-in-process",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-subprocess-local",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-system-prompt",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-terminal",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-terminal-bash",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-time-context",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-token-meter",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-agent-team",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-ask-user",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-bash",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-bash-persistent",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-call-timeout-policy",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-cordis/host",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-executor-native",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-executor-ptc",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-fs",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-fs-search",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-goal",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-jobs",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-office",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-present",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-pwsh",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-pwsh-persistent",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-schedule",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-session-control",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-skill",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-subagent",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-subagent-control",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-subagent/model-selection-settings",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-todo",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-web",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-workflow",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tool-workspace-dependencies",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-tools",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-typert-loader",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-typert-registry",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-upstream-skills",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-user-questions",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-web",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-web-app",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-web-deepseek-api",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-web-fetch-http",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-web-search-deepseek",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-workflow-ptc",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-working-directory",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-workspace",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
    LegacyAdmission {
        name: "@deepseek-ai/dsh-workspace-changes",
        reason: "first-party product compatibility admission pending native factory implementation",
    },
];

pub fn legacy_admission(name: &str) -> Option<&'static LegacyAdmission> {
    EXPLICIT_LEGACY_ADMISSIONS
        .iter()
        .find(|admission| admission.name == name)
}

/// How one composed row is expected to resolve before activation starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionResolution {
    NativeFactory,
    DeclarativeGroup,
    AdmittedLegacy,
    UnadmittedLegacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionInventoryRow {
    pub id: String,
    pub name: String,
    pub resolution: CompositionResolution,
    pub admission_reason: Option<&'static str>,
}

/// Inventory the actual composed tree, including rows later disabled by an
/// expression. The vec is bounded by the patch input and dropped with boot
/// diagnostics; no cache or process-global state is retained.
pub fn inventory_composition(
    composition: &Composition,
    registry: &Registry,
) -> Vec<CompositionInventoryRow> {
    fn rows(
        values: &[dsh_prelude::serde_json::Value],
        registry: &Registry,
        output: &mut Vec<CompositionInventoryRow>,
    ) {
        for value in values {
            let Some(name) = value["name"].as_str() else {
                continue;
            };
            let id = value["id"].as_str().unwrap_or("<anonymous>").to_owned();
            if value["group"].as_bool() == Some(true) {
                output.push(CompositionInventoryRow {
                    id,
                    name: name.to_owned(),
                    resolution: CompositionResolution::DeclarativeGroup,
                    admission_reason: None,
                });
                if let Some(children) = value["config"].as_array() {
                    rows(children, registry, output);
                }
                continue;
            }
            let (resolution, admission_reason) = if registry.has_native(name) {
                (CompositionResolution::NativeFactory, None)
            } else if let Some(admission) = legacy_admission(name) {
                (
                    CompositionResolution::AdmittedLegacy,
                    Some(admission.reason),
                )
            } else {
                (CompositionResolution::UnadmittedLegacy, None)
            };
            output.push(CompositionInventoryRow {
                id,
                name: name.to_owned(),
                resolution,
                admission_reason,
            });
        }
    }
    let mut output = Vec::new();
    rows(&composition.tree.entries, registry, &mut output);
    output
}

/// Activation outcome used by the boot diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootDiffResolution {
    NativeFactory,
    DeclarativeGroup,
    IntentionalLegacy,
    UnexpectedLegacy,
    Inactive,
}

/// One composed row reconciled with its actual activation provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootDiffRow {
    pub id: String,
    pub name: String,
    pub planned: CompositionResolution,
    pub actual: BootDiffResolution,
}

/// Diff the pre-boot inventory against mounted rows. Allocation is linear in
/// the composed row count and retained only as boot diagnostic metadata.
pub fn boot_diff(
    inventory: &[CompositionInventoryRow],
    activations: &[dsh_vendor_loader::units::u101b::ActivationRecord],
) -> Vec<BootDiffRow> {
    inventory
        .iter()
        .map(|row| {
            let actual = match activations
                .iter()
                .find(|activation| activation.id == row.id)
            {
                None => BootDiffResolution::Inactive,
                Some(activation) => match activation.kind {
                    dsh_vendor_loader::units::u101b::ActivationKind::Native => {
                        BootDiffResolution::NativeFactory
                    }
                    dsh_vendor_loader::units::u101b::ActivationKind::Group => {
                        BootDiffResolution::DeclarativeGroup
                    }
                    dsh_vendor_loader::units::u101b::ActivationKind::Legacy { .. } => {
                        if row.resolution == CompositionResolution::AdmittedLegacy {
                            BootDiffResolution::IntentionalLegacy
                        } else {
                            BootDiffResolution::UnexpectedLegacy
                        }
                    }
                },
            };
            BootDiffRow {
                id: row.id.clone(),
                name: row.name.clone(),
                planned: row.resolution,
                actual,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_vendor_loader::units::u101b::{ActivationKind, ActivationRecord};

    #[test]
    fn native_rows_are_not_legacy_admissions() {
        for name in [
            "@deepseek-ai/dsh-llm",
            "@deepseek-ai/dsh-web-app/startup",
            "@deepseek-ai/dsh-sdk-app",
            "@deepseek-ai/dsh-acp-app",
            "@deepseek-ai/dsh-session-persistence-jsonl",
            "@deepseek-ai/dsh-tool-cordis",
        ] {
            assert!(legacy_admission(name).is_none(), "{name}");
        }
    }

    #[test]
    fn legacy_inventory_is_exact_and_explicit() {
        let admitted = legacy_admission("@deepseek-ai/dsh-agent").expect("admission");
        assert!(admitted.reason.contains("compatibility admission"));
        assert!(legacy_admission("@deepseek-ai/dsh-not-a-product-row").is_none());
    }

    #[test]
    fn boot_diff_marks_native_intentional_and_unexpected_resolution() {
        let inventory = vec![
            CompositionInventoryRow {
                id: "native".into(),
                name: "native-package".into(),
                resolution: CompositionResolution::NativeFactory,
                admission_reason: None,
            },
            CompositionInventoryRow {
                id: "legacy".into(),
                name: "@deepseek-ai/dsh-agent".into(),
                resolution: CompositionResolution::AdmittedLegacy,
                admission_reason: Some("admitted"),
            },
            CompositionInventoryRow {
                id: "unexpected".into(),
                name: "@deepseek-ai/dsh-unexpected".into(),
                resolution: CompositionResolution::UnadmittedLegacy,
                admission_reason: None,
            },
        ];
        let activations = vec![
            ActivationRecord {
                id: "native".into(),
                name: "native-package".into(),
                kind: ActivationKind::Native,
            },
            ActivationRecord {
                id: "legacy".into(),
                name: "@deepseek-ai/dsh-agent".into(),
                kind: ActivationKind::Legacy {
                    specifier: "agent.js".into(),
                },
            },
            ActivationRecord {
                id: "unexpected".into(),
                name: "@deepseek-ai/dsh-unexpected".into(),
                kind: ActivationKind::Legacy {
                    specifier: "unexpected.js".into(),
                },
            },
        ];
        let diff = boot_diff(&inventory, &activations);
        assert_eq!(
            diff.iter().map(|row| row.actual).collect::<Vec<_>>(),
            vec![
                BootDiffResolution::NativeFactory,
                BootDiffResolution::IntentionalLegacy,
                BootDiffResolution::UnexpectedLegacy,
            ]
        );
    }
}
