use std::time::Instant;

use dsh_ui_prelude::{
    Locale,
    gpui::{
        AnyView, Context, FocusHandle, IntoElement, Render, SharedString, Window, div, prelude::*,
    },
};

use super::{Audit, Copy, Progress, State, boot_view};

/// Cleanup returned by one renderer mount.
pub type MountDisposer = Box<dyn FnOnce() + 'static>;

/// Dependency-driven renderer mount state.
///
/// This is the native equivalent of `ctx.inject(['uiRenderer'], ...)` in the
/// source: the dependency fiber can exist before the service arrives, every
/// replacement disposes the previous mount before installing the next one, and
/// service removal unmounts without installing anything.
#[derive(Default)]
pub struct RendererMount {
    mounted: Option<MountDisposer>,
}

impl RendererMount {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install one renderer effect, unmounting the previous renderer first.
    pub fn install(&mut self, mount: impl FnOnce() -> MountDisposer) {
        self.unmount();
        self.mounted = Some(mount());
    }

    /// Remove the active renderer effect, if one is mounted.
    pub fn unmount(&mut self) {
        if let Some(dispose) = self.mounted.take() {
            dispose();
        }
    }

    pub fn is_mounted(&self) -> bool {
        self.mounted.is_some()
    }
}

impl Drop for RendererMount {
    fn drop(&mut self) {
        self.unmount();
    }
}

impl EntryFailure {
    /// Exact line this entry contributes to a fatal activation report.
    pub fn fatal_line(&self) -> String {
        format!(
            "{}{}: {}",
            self.id,
            if self.required { " (required)" } else { "" },
            self.state.reason()
        )
    }

    /// Exact line this entry contributes to an optional-entry warning.
    pub fn warning_line(&self) -> String {
        format!("{}: {}", self.id, self.state.reason())
    }
}

fn entry_noun(count: usize) -> &'static str {
    if count == 1 { "entry" } else { "entries" }
}

fn fatal_report(failures: &[EntryFailure]) -> String {
    let required = failures.iter().filter(|failure| failure.required).count();
    let lines = failures
        .iter()
        .map(EntryFailure::fatal_line)
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "web boot: {required} required {} did not activate\n{lines}",
        entry_noun(required)
    )
}

fn warning_report(failures: &[EntryFailure]) -> String {
    let count = failures.len();
    let lines = failures
        .iter()
        .map(EntryFailure::warning_line)
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "web boot: warning: {count} {} did not activate\n{lines}",
        entry_noun(count)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt(u64);

#[derive(Debug, PartialEq, Eq)]
pub struct EntryFailure {
    pub id: String,
    pub state: State,
    pub required: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BootOutcome {
    Stale,
    Mounted(Vec<EntryFailure>),
    Failed(Vec<EntryFailure>),
}

impl BootOutcome {
    /// The exact warning a successful mount with inactive optional entries must log.
    pub fn warning_message(&self) -> Option<String> {
        match self {
            Self::Mounted(failures) if !failures.is_empty() => Some(warning_report(failures)),
            _ => None,
        }
    }

    /// The exact fatal report a failed mount leaves on the boot page.
    pub fn failure_message(&self) -> Option<String> {
        match self {
            Self::Failed(failures) => Some(fatal_report(failures)),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Boot {
    generation: u64,
    pending: Option<Attempt>,
    progress: Progress,
}

impl Boot {
    fn begin(&mut self, roster: impl IntoIterator<Item = String>) -> Attempt {
        self.generation += 1;
        let attempt = Attempt(self.generation);
        self.pending = Some(attempt);
        self.progress = Progress::for_roster(roster);
        attempt
    }

    fn update(&mut self, attempt: Attempt, id: String, state: State) -> bool {
        if self.pending != Some(attempt) {
            return false;
        }
        self.progress.update(id, state);
        true
    }

    fn fail(&mut self, attempt: Attempt, report: String) -> bool {
        if self.pending != Some(attempt) {
            return false;
        }
        self.pending = None;
        self.progress.fail(report);
        true
    }

    fn finish(&mut self, attempt: Attempt) -> BootOutcome {
        if self.pending != Some(attempt) {
            return BootOutcome::Stale;
        }
        self.pending = None;
        let (fatal, failures) = match self.progress.audit() {
            Audit::Ready => return BootOutcome::Mounted(Vec::new()),
            Audit::Warning(failures) => (false, failures),
            Audit::Fatal(failures) => (true, failures),
        };
        let failures: Vec<_> = failures
            .into_iter()
            .map(|failure| EntryFailure {
                id: failure.id.to_owned(),
                state: failure.state.clone(),
                required: failure.required,
            })
            .collect();
        if fatal {
            self.progress.fail(fatal_report(&failures));
            BootOutcome::Failed(failures)
        } else {
            BootOutcome::Mounted(failures)
        }
    }
}

pub struct ShellMount {
    boot: Boot,
    shell: Option<AnyView>,
    start: Instant,
    focus: FocusHandle,
    copy: Copy,
    dark: bool,
    reduced_motion: bool,
    code_family: SharedString,
}

impl ShellMount {
    pub fn new(
        locale: Locale,
        dark: bool,
        reduced_motion: bool,
        code_family: SharedString,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            boot: Boot::default(),
            shell: None,
            start: Instant::now(),
            focus: cx.focus_handle(),
            copy: Copy::for_locale(locale),
            dark,
            reduced_motion,
            code_family,
        }
    }

    pub fn begin(
        &mut self,
        roster: impl IntoIterator<Item = String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Attempt {
        self.shell = None;
        self.start = Instant::now();
        window.focus(&self.focus);
        cx.notify();
        self.boot.begin(roster)
    }

    pub fn update_entry(
        &mut self,
        attempt: Attempt,
        id: String,
        state: State,
        cx: &mut Context<Self>,
    ) {
        if self.boot.update(attempt, id, state) {
            cx.notify();
        }
    }

    pub fn fail(&mut self, attempt: Attempt, report: String, cx: &mut Context<Self>) {
        if self.boot.fail(attempt, report) {
            cx.notify();
        }
    }

    pub fn finish(
        &mut self,
        attempt: Attempt,
        shell: AnyView,
        initial_focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BootOutcome {
        let outcome = self.boot.finish(attempt);
        if matches!(outcome, BootOutcome::Mounted(_)) {
            self.shell = Some(shell);
            if let Some(focus) = initial_focus {
                window.focus(focus);
            } else {
                window.blur();
            }
        }
        if outcome != BootOutcome::Stale {
            cx.notify();
        }
        outcome
    }
}

impl Render for ShellMount {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(shell) = &self.shell {
            return shell.clone().into_any_element();
        }
        div()
            .id("native-shell-boot")
            .track_focus(&self.focus)
            .size_full()
            .child(boot_view(
                &self.boot.progress,
                &self.copy,
                self.dark,
                self.start.elapsed(),
                self.reduced_motion,
                self.code_family.clone(),
                window,
            ))
            .into_any_element()
    }
}

impl Copy {
    pub fn for_locale(_locale: Locale) -> Self {
        // Boot copy is fixed in the source because this page exists before the
        // locale feature can activate.
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u143c::REQUIRED;

    #[test]
    fn renderer_replacement_unmounts_the_previous_effect_before_mounting_the_next() {
        use std::sync::{Arc, Mutex};

        let events = Arc::new(Mutex::new(Vec::new()));
        let mut mount = RendererMount::new();
        for id in ["first", "second"] {
            let events = events.clone();
            mount.install(move || {
                events.lock().unwrap().push(format!("mount-{id}"));
                let events = events.clone();
                Box::new(move || events.lock().unwrap().push(format!("unmount-{id}")))
            });
        }
        assert_eq!(
            events.lock().unwrap().as_slice(),
            ["mount-first", "unmount-first", "mount-second"]
        );
        mount.unmount();
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [
                "mount-first",
                "unmount-first",
                "mount-second",
                "unmount-second"
            ]
        );
        assert!(!mount.is_mounted());
    }

    #[test]
    fn replacement_rejects_old_loader_events_and_surfaces_optional_warning_at_quiescence() {
        let mut boot = Boot::default();
        let first = boot.begin([REQUIRED[0].into()]);
        let next = boot.begin([REQUIRED[0].into(), "optional".into()]);
        assert!(!boot.update(first, REQUIRED[0].into(), State::Active));
        assert_eq!(boot.finish(first), BootOutcome::Stale);
        assert!(boot.update(next, REQUIRED[0].into(), State::Active));
        assert!(boot.update(next, "optional".into(), State::ImportFailed(None)));
        assert!(boot.progress.failure().is_none());
        let outcome = boot.finish(next);
        assert_eq!(
            outcome.warning_message().as_deref(),
            Some(
                "web boot: warning: 1 entry did not activate\noptional: import failed (see console for the import error)"
            )
        );
        assert!(
            matches!(outcome, BootOutcome::Mounted(failures) if failures.len() == 1 && !failures[0].required)
        );
        assert!(!boot.update(next, "optional".into(), State::Active));
    }

    #[test]
    fn a_pending_required_entry_leaves_the_boot_failure_surface_mounted() {
        let mut boot = Boot::default();
        let attempt = boot.begin([REQUIRED[0].into()]);
        assert!(boot.update(attempt, REQUIRED[0].into(), State::Pending(vec![])));
        assert!(
            matches!(boot.finish(attempt), BootOutcome::Failed(failures) if failures[0].required)
        );
        assert_eq!(
            boot.progress.failure(),
            Some(
                "web boot: 1 required entry did not activate\n@deepseek-ai/dsh-client-modules (required): pending (waiting for services: unknown)"
            )
        );
    }
}
