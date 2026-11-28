//! Native startup status and fallback view before feature activation.

use std::{collections::BTreeSet, f32::consts::TAU, time::Duration};

use dsh_ui_prelude::{
    Appearance, Platform, Theme,
    gpui::{
        Div, FontWeight, Hsla, PathBuilder, SharedString, Window, canvas, div, point, prelude::*,
        px,
    },
};

pub mod audit;
pub mod boot;
pub mod composition;
pub mod injections;
mod mount;
pub mod platform;
pub mod recall;
pub mod regions;
pub mod seed;

pub use audit::{
    ActivationFailure, EntriesAudit, EntryStateLabel, FiberProjection, FiberState,
    LoaderEntryProjection, LoaderEntryState, REQUIRED_CLIENT_ENTRY_NAMES, STATE_LABELS,
    assert_entries_active, audit_entries, is_required_client_entry,
};
pub use boot::{
    AppBootHost, AppWebEntry, BootManifest, BootPluginRow, BootSeams, ClientBootAdapter,
    ClientModuleCreateOptions, EntryStateCallback, TransportHooks, activation_failure, boot_client,
    client_module_create_options, project_internal_status, resolve_transport_hooks,
};
pub use composition::{
    ACCOUNT_SETTINGS_MODULE, AGENT_PRESET_MODULE, BrowserActivationDiagnostic,
    BrowserActivationReport, BrowserEntryState, BrowserManifestRow, BrowserModule,
    BrowserModuleFactory, BrowserSlotDeclaration, BrowserSlotEntry, BrowserSlotKind,
    BrowserSlotRegistry, BrowserSlotScope, BrowserValue, CompositionError, GENERAL_SETTINGS_MODULE,
    MODELS_SETTINGS_MODULE, PLUGIN_SETTINGS_MODULE, SETTINGS_ACCOUNT_PANEL_SLOT,
    SETTINGS_AGENT_PRESETS_PANEL_SLOT, SETTINGS_GENERAL_PANEL_SLOT, SETTINGS_LAUNCHER_SLOT,
    SETTINGS_MODELS_FOOTER_SLOT, SETTINGS_MODELS_PANEL_SLOT, SETTINGS_MODELS_PROVIDER_CARD_SLOT,
    SETTINGS_PLUGINS_PANEL_SLOT, SETTINGS_SECTIONS_SLOT, SETTINGS_SHELL_MODULE,
    SettingsSectionContribution, SettingsSectionModule, SettingsShellModule,
    activate_browser_modules, activate_static_settings_manifest, browser_settings_manifest_rows,
    declare_settings_slots,
};
pub use injections::{
    IndexInjection, IndexInjectionError, IndexInjectionPlacement, IndexInjectionSink,
    InlineStyleViolation, RecordingInjectionSink, apply_index_injections,
    validate_no_inline_style_rows,
};
pub use mount::{Attempt, BootOutcome, EntryFailure, MountDisposer, RendererMount, ShellMount};
pub use platform::{PLATFORM_MODULES, PRELOADED_CLIENT_EXTERNALS, STATIC_MODULE_MANIFEST_EXPORT};
pub use regions::{
    DRAG_CONTROLS_MARK, DRAG_EXCLUDE_MARK, DRAG_MARK, INTERACTIVE_SELECTOR, RECALL_MARK,
    ROW_SELECTOR, RegionRect, contains_point, is_draggable_at,
};
pub use seed::{
    ClientBundleRequire, ClientModuleMeta, ClientModuleStylesheetDescriptor, CompiledMetaShape,
    CompiledModuleShape, DshClientModuleManifest, StaticLinkedError,
    platform as platform_module_manifest, static_module_order, validate_compiled_module,
    verify_static_module_table,
};

/// Compatibility alias used by the first native shell integration.
pub const REQUIRED: &[&str] = &REQUIRED_CLIENT_ENTRY_NAMES;

/// Audit projection of one loader entry. `ImportFailed` is the native boot
/// adapter's projection of a fiberless entry; it renders as the source label
/// `failed` while retaining whether the module system recorded an import error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Pending(Vec<String>),
    Loading,
    Active,
    ImportFailed(Option<String>),
    Failed(Option<String>),
    Disposed,
    Unloading,
}

impl State {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }

    pub fn renders_failed(&self) -> bool {
        matches!(self, Self::ImportFailed(_) | Self::Failed(_))
    }

    /// Exact reason fragment assigned by the activation audit.
    pub fn reason(&self) -> String {
        match self {
            Self::Pending(missing) => {
                let noun = if missing.len() == 1 {
                    "service"
                } else {
                    "services"
                };
                format!(
                    "pending (waiting for {noun}: {})",
                    if missing.is_empty() {
                        "unknown".to_owned()
                    } else {
                        missing.join(", ")
                    }
                )
            }
            Self::Loading => "loading".into(),
            Self::Active => "active".into(),
            Self::ImportFailed(Some(error)) => format!("import failed: {error}"),
            Self::ImportFailed(None) => "import failed (see console for the import error)".into(),
            Self::Failed(Some(error)) => format!("failed: {error}"),
            Self::Failed(None) => "failed".into(),
            Self::Disposed => "disposed".into(),
            Self::Unloading => "unloading".into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Failure<'a> {
    pub id: &'a str,
    pub state: &'a State,
    pub required: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Audit<'a> {
    Ready,
    Warning(Vec<Failure<'a>>),
    Fatal(Vec<Failure<'a>>),
}

/// Framework-free boot-page model.
///
/// This mirrors the source `BootPage`: the total roster is independent of the
/// states received so far, activation is counted monotonically (an entry that
/// once activated still grew the arc), and insertion order is report order.
#[derive(Default)]
pub struct Progress {
    entries: Vec<(String, State)>,
    active_once: BTreeSet<String>,
    total: usize,
    failure: Option<String>,
}

impl Progress {
    pub fn for_roster(ids: impl IntoIterator<Item = String>) -> Self {
        let mut result = Self::default();
        for id in ids {
            result.total += 1;
            result.update(id, State::Loading);
        }
        result
    }

    /// Set the complete boot roster size represented by the progress arc.
    pub fn set_total(&mut self, total: usize) {
        self.total = total;
    }

    pub fn update(&mut self, id: String, state: State) {
        if state == State::Active {
            self.active_once.insert(id.clone());
        }
        if let Some((_, stored)) = self.entries.iter_mut().find(|(entry, _)| *entry == id) {
            *stored = state;
        } else {
            self.entries.push((id, state));
        }
    }

    pub fn fail(&mut self, failure: String) {
        self.failure = Some(failure);
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn entries(&self) -> &[(String, State)] {
        &self.entries
    }

    /// Failed entries in their first insertion order, as the boot page lists them.
    pub fn failed_entries(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(_, state)| state.renders_failed())
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// Progress-arc angle: 72 degrees plus at most 216 degrees of activation.
    pub fn arc_degrees(&self) -> u16 {
        if self.total == 0 {
            return 72;
        }
        let ratio = (self.active_once.len() as f64 / self.total as f64).min(1.);
        (72. + ratio * 216.).round() as u16
    }

    /// Audit entries that did not reach `active` at loader quiescence.
    pub fn audit(&self) -> Audit<'_> {
        let failures: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, state)| !state.is_active())
            .map(|(id, state)| Failure {
                id,
                state,
                required: is_required_client_entry(id),
            })
            .collect();
        if failures.iter().any(|failure| failure.required) {
            Audit::Fatal(failures)
        } else if failures.is_empty() {
            Audit::Ready
        } else {
            Audit::Warning(failures)
        }
    }
}

/// Fixed boot-page copy. The source page is framework-free and runs before the
/// locale feature activates, so these strings intentionally stay English.
pub struct Copy {
    pub loading: SharedString,
    pub failed: SharedString,
}

impl Default for Copy {
    fn default() -> Self {
        Self {
            loading: "Loading plugins…".into(),
            failed: "Failed to load plugins".into(),
        }
    }
}

/// Browser boot palette resolved from the generated design-token sheet.
///
/// The boot page predates the theme service, but it still may not fork color
/// values. `Platform::Linux` selects the non-vibrancy token layer because this
/// page models the browser document rather than native macOS window chrome.
pub fn boot_palette(dark: bool) -> dsh_ui_prelude::Palette {
    Theme::palette_for(
        if dark {
            Appearance::Dark
        } else {
            Appearance::Light
        },
        Platform::Linux,
    )
}

/// GPUI rendering adapter for the framework-free boot page.
pub fn boot_view(
    progress: &Progress,
    copy: &Copy,
    dark: bool,
    elapsed: Duration,
    _reduced_motion: bool,
    code_family: SharedString,
    window: &mut Window,
) -> Div {
    let palette = boot_palette(dark);
    let background = palette.alias_bg_base;
    let label = palette.alias_label_primary;
    let secondary = palette.alias_label_secondary;
    let tertiary = palette.alias_label_tertiary;
    let track = palette.alias_border_l2;
    let card = div().flex().flex_col().items_center().gap(px(16.)).child(
        div()
            .text_size(px(16.))
            .line_height(px(24.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(label)
            .child("HARNESS"),
    );
    let failed_entries = progress.failed_entries();
    let card = if progress.failure.is_some() || !failed_entries.is_empty() {
        let failure_item = |text: String| {
            div()
                .font_family(code_family.clone())
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(secondary)
                .child(SharedString::from(text))
        };
        let report = div()
            .id("boot-failure-report")
            .max_w(px(480.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(label)
                    .child(copy.failed.clone()),
            )
            .children(
                failed_entries
                    .iter()
                    .map(|id| failure_item((*id).to_owned())),
            );
        let report = if let Some(failure) = progress.failure() {
            report.child(failure_item(failure.to_owned()))
        } else {
            report
        };
        card.child(report)
    } else {
        window.request_animation_frame();
        let offset = (elapsed.as_secs_f64() / 0.8).fract() as f32 * TAU;
        card.child(spinner(
            label.into(),
            track.into(),
            offset,
            progress.arc_degrees(),
        ))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(tertiary)
                .child(copy.loading.clone()),
        )
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(background)
        .child(card)
}

fn spinner(color: Hsla, track: Hsla, offset: f32, arc: u16) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let center = bounds.center();
            let circle = point(px(9.), px(9.));
            let point_at = |theta: f32| center + point(px(9. * theta.cos()), px(9. * theta.sin()));
            let mut ring = PathBuilder::stroke(px(2.));
            ring.move_to(point_at(0.));
            ring.arc_to(circle, px(0.), false, true, point_at(TAU / 2.));
            ring.arc_to(circle, px(0.), false, true, point_at(0.));
            ring.close();
            if let Ok(ring) = ring.build() {
                window.paint_path(ring, track);
            }
            let mut trail = PathBuilder::stroke(px(2.));
            let start = offset - TAU / 4.;
            let radians = f32::from(arc).to_radians();
            trail.move_to(point_at(start));
            trail.arc_to(circle, px(0.), arc > 180, true, point_at(start + radians));
            if let Ok(trail) = trail.build() {
                window.paint_path(trail, color);
            }
        },
    )
    .size(px(20.))
    .flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_palette_uses_the_generated_tokens_for_the_boot_colors() {
        use dsh_ui_prelude::gpui::{Rgba, rgb};

        fn assert_color_eq(actual: Rgba, expected: Rgba) {
            for (actual, expected) in [
                (actual.r, expected.r),
                (actual.g, expected.g),
                (actual.b, expected.b),
                (actual.a, expected.a),
            ] {
                assert!(
                    (actual - expected).abs() < 0.000_01,
                    "{actual:?} != {expected:?}"
                );
            }
        }

        let light = boot_palette(false);
        assert_color_eq(light.alias_bg_base, rgb(0xffffff));
        assert_color_eq(light.alias_label_primary, rgb(0x0f1115));
        assert_color_eq(light.alias_label_secondary, rgb(0x61666b));
        assert_color_eq(light.alias_label_tertiary, rgb(0x81858c));
        assert_eq!(light.alias_border_l2.a, 0.1);
        assert_eq!(light.alias_border_l2.r, 0.0);
        let dark = boot_palette(true);
        assert_color_eq(dark.alias_bg_base, rgb(0x151517));
        assert_color_eq(dark.alias_label_primary, rgb(0xf9fafb));
        assert_color_eq(dark.alias_label_secondary, rgb(0xcfd3d6));
        assert_color_eq(dark.alias_label_tertiary, rgb(0xadb2b8));
        assert_eq!(dark.alias_border_l2.a, 0.12);
        assert_eq!(dark.alias_border_l2.r, 1.0);
    }

    #[test]
    fn progress_arc_uses_the_configured_roster_total_and_counts_activation_once() {
        let mut progress = Progress::default();
        progress.set_total(2);
        assert_eq!(progress.arc_degrees(), 72);
        progress.update("a".into(), State::Active);
        assert_eq!(progress.arc_degrees(), 180);
        progress.update("b".into(), State::Loading);
        assert_eq!(progress.arc_degrees(), 180);
        progress.update("b".into(), State::Active);
        assert_eq!(progress.arc_degrees(), 288);
        progress.update("b".into(), State::Failed(None));
        assert_eq!(progress.arc_degrees(), 288);
    }

    #[test]
    fn inactive_optional_entries_warn_but_an_inactive_required_entry_prevents_boot() {
        let mut progress = Progress::for_roster(["optional".to_owned(), REQUIRED[0].to_owned()]);
        progress.update(REQUIRED[0].to_owned(), State::Active);
        progress.update(
            "optional".to_owned(),
            State::ImportFailed(Some("missing".into())),
        );
        assert!(matches!(progress.audit(), Audit::Warning(failures) if failures.len() == 1));
        progress.update(REQUIRED[0].to_owned(), State::Failed(None));
        assert!(
            matches!(progress.audit(), Audit::Fatal(failures) if failures.iter().any(|failure| failure.required))
        );
    }

    #[test]
    fn failed_entries_are_projected_in_insertion_order() {
        let mut progress = Progress::default();
        progress.update("z".into(), State::Failed(None));
        progress.update("ok".into(), State::Active);
        progress.update("a".into(), State::ImportFailed(None));
        assert_eq!(progress.failed_entries(), ["z", "a"]);
    }

    #[test]
    fn reasons_match_the_web_boot_audit_vocabulary() {
        assert_eq!(
            State::Pending(vec!["theme".into()]).reason(),
            "pending (waiting for service: theme)"
        );
        assert_eq!(
            State::Pending(vec![]).reason(),
            "pending (waiting for services: unknown)"
        );
        assert_eq!(
            State::ImportFailed(None).reason(),
            "import failed (see console for the import error)"
        );
        assert_eq!(
            State::Failed(Some("Error: boom".into())).reason(),
            "failed: Error: boom"
        );
    }
}
