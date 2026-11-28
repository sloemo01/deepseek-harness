//! Concrete browser composition application shell.
//!
//! The shell owns the static manifest, module lifecycle, slot registry, and
//! activation diagnostics. It does not own feature business objects: feature
//! plugins publish those through services and slots during activation.

use std::rc::Rc;

use super::composition::{
    BrowserCompositionContext, BrowserModuleRegistry, BrowserPlugin, PluginActivation,
    PluginLifecycleState, declare_shell_root_slots, install_chat_shell_features,
    install_interaction_feature_declarations, static_browser_manifest,
};

/// User-visible boot state of the composed browser client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserCompositionStatus {
    Created,
    Active,
    Failed(Vec<String>),
    Disposed,
}

/// One activation diagnostic row projected for boot UI/log collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationDiagnostic {
    pub plugin: String,
    pub severity: &'static str,
    pub message: String,
}

/// Native browser application composition root. WASM hosts construct this on
/// the single browser thread; native GPUI hosts construct it on the UI thread.
pub struct BrowserClientComposition {
    pub context: BrowserCompositionContext,
    pub registry: BrowserModuleRegistry,
    pub status: BrowserCompositionStatus,
}

impl BrowserClientComposition {
    pub fn new() -> Self {
        Self {
            context: BrowserCompositionContext::new(),
            registry: BrowserModuleRegistry::new(),
            status: BrowserCompositionStatus::Created,
        }
    }

    /// Install the static shell graph. The root shell entry declares exactly the
    /// shell-owned slots under which feature plugins contribute.
    pub fn install_shell(&mut self) -> Result<(), String> {
        declare_shell_root_slots(&mut self.context).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Register the statically linked Chat feature migration. Feature activation
    /// remains represented in diagnostics because rows owned by not-yet-active
    /// sibling features must fail loudly rather than disappear.
    pub fn install_static_chat_features(&mut self) -> Vec<String> {
        let report = install_chat_shell_features(&mut self.context);
        let interaction_report = install_interaction_feature_declarations(&mut self.context);
        let mut diagnostics = report.failures;
        diagnostics.extend(interaction_report.failures);
        diagnostics.push(format!(
            "web boot: ui-chat installed {} slot registrations and {} factories",
            report.registered, report.factories
        ));
        diagnostics.push(format!(
            "web boot: interactions installed {} slot registrations and {} factories",
            interaction_report.registered, interaction_report.factories
        ));
        diagnostics
    }

    /// Register one manifest-backed plugin implementation. The row identity and
    /// dependency list must come from `static_browser_manifest`; implementations
    /// are concrete statically linked modules in native/WASM assembly.
    pub fn register_plugin(&mut self, plugin: BrowserPlugin) -> Result<(), String> {
        let id = plugin.id.clone();
        if !static_browser_manifest().iter().any(|row| row.id == id) {
            return Err(format!(
                "web boot: {id} is absent from the static browser manifest"
            ));
        }
        self.registry
            .register(plugin)
            .map_err(|error| error.message)
    }

    /// Activate all registered static plugins and install statically linked shell
    /// feature declarations. This function is synchronous because WASM module
    /// factories are statically linked; asynchronous bundle loading remains in
    /// the u143c adapter lane above this composition root.
    pub fn activate(&mut self) {
        if let Err(error) = self.install_shell() {
            self.status = BrowserCompositionStatus::Failed(vec![error]);
            return;
        }
        let mut diagnostics = self.install_static_chat_features();
        diagnostics.extend(self.registry.activate_all(&mut self.context));
        let failed = self
            .registry
            .diagnostics_report()
            .into_iter()
            .collect::<Vec<_>>();
        if failed.is_empty() {
            self.status = BrowserCompositionStatus::Active;
        } else {
            self.status = BrowserCompositionStatus::Failed(failed);
        }
        for diagnostic in diagnostics {
            self.context.warn(diagnostic);
        }
    }

    pub fn active_plugins(&self) -> Vec<String> {
        static_browser_manifest()
            .iter()
            .filter(|row| self.registry.state(row.id) == Some(PluginLifecycleState::Active))
            .map(|row| row.id.to_owned())
            .collect()
    }

    /// Dispose active plugin effects newest-first. Slot registrations installed
    /// through registration handles are disposed by their feature plugins; the
    /// static shell root remains a composition artifact until the whole context drops.
    pub fn shutdown(&mut self) {
        self.registry.shutdown();
        self.status = BrowserCompositionStatus::Disposed;
    }
}

impl Default for BrowserClientComposition {
    fn default() -> Self {
        Self::new()
    }
}

/// Convenience plugin constructor for statically linked feature modules.
pub fn static_plugin(
    id: &str,
    apply: impl Fn(&mut BrowserCompositionContext) -> Result<PluginActivation, String> + 'static,
) -> Result<BrowserPlugin, String> {
    let Some(row) = static_browser_manifest()
        .into_iter()
        .find(|row| row.id == id)
    else {
        return Err(format!(
            "web boot: {id} is absent from the static browser manifest"
        ));
    };
    Ok(BrowserPlugin {
        id: row.id.into(),
        inject: row.inject.iter().map(|service| (*service).into()).collect(),
        provides: Vec::new(),
        apply: Rc::new(apply),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_installs_shell_and_chat_slots() {
        let mut app = BrowserClientComposition::new();
        app.activate();
        assert!(matches!(
            app.status,
            BrowserCompositionStatus::Active | BrowserCompositionStatus::Failed(_)
        ));
        assert!(
            app.context
                .diagnostics()
                .iter()
                .any(|row| row.contains("ui-chat installed"))
        );
    }

    #[test]
    fn unmanifested_plugins_are_rejected() {
        let mut app = BrowserClientComposition::new();
        assert!(static_plugin("not-a-manifest-row", |_| Ok(PluginActivation::default())).is_err());
        let plugin = BrowserPlugin {
            id: "not-a-manifest-row".into(),
            inject: Vec::new(),
            provides: Vec::new(),
            apply: Rc::new(|_| Ok(PluginActivation::default())),
        };
        assert!(app.register_plugin(plugin).is_err());
    }
}

use super::accessibility::{AccessibilityNode, LiveRegion, SemanticRole};
use super::locale::{BrowserCopyKey, BrowserLocalizer};
use crate::units::u143c::{Copy, Progress};
use dsh_ui_prelude::gpui::SharedString;

/// Localized semantic metadata for conversation navigation chrome.
pub fn navigation_accessibility(localizer: &BrowserLocalizer) -> AccessibilityNode {
    AccessibilityNode::labelled(
        SemanticRole::Navigation,
        BrowserCopyKey::TurnNavigationLabel,
        localizer.text(BrowserCopyKey::TurnNavigationLabel),
    )
}

/// Project boot progress into semantic nodes. Boot copy itself remains the
/// fixed pre-locale contract; accessibility structure is explicit even before
/// the localized feature composition mounts.
pub fn boot_accessibility(progress: &Progress, copy: &Copy) -> Vec<AccessibilityNode> {
    if progress.failure().is_some() || !progress.failed_entries().is_empty() {
        return vec![AccessibilityNode {
            role: SemanticRole::Alert,
            label: copy.failed.clone(),
            copy_key: None,
            live: Some(LiveRegion::Assertive),
            value_now: None,
            value_max: None,
        }];
    }
    vec![AccessibilityNode {
        role: SemanticRole::ProgressBar,
        label: SharedString::from(copy.loading.to_string()),
        copy_key: None,
        live: Some(LiveRegion::Polite),
        value_now: Some(progress.arc_degrees()),
        value_max: Some(288),
    }]
}

#[cfg(test)]
mod accessibility_tests {
    use super::*;
    use crate::units::u143c::State;
    use dsh_ui_prelude::Locale;

    #[test]
    fn localized_navigation_label_is_semantic_metadata() {
        let localizer = BrowserLocalizer::new(Locale::Zh);
        let node = navigation_accessibility(&localizer);
        assert_eq!(node.role.aria_role(), "navigation");
        assert_eq!(node.label, "轮次导航");
        assert_eq!(node.copy_key, Some(BrowserCopyKey::TurnNavigationLabel));
    }

    #[test]
    fn boot_progress_and_failure_have_distinct_live_semantics() {
        let mut progress = Progress::default();
        progress.set_total(2);
        progress.update("a".into(), State::Active);
        let copy = Copy::default();
        let loading = boot_accessibility(&progress, &copy);
        assert_eq!(loading[0].role, SemanticRole::ProgressBar);
        assert_eq!(loading[0].live, Some(LiveRegion::Polite));
        assert_eq!(loading[0].value_now, Some(180));
        progress.fail("failed".into());
        let failure = boot_accessibility(&progress, &copy);
        assert_eq!(failure[0].role, SemanticRole::Alert);
        assert_eq!(failure[0].live, Some(LiveRegion::Assertive));
    }
}
