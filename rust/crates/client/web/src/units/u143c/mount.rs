use std::time::Instant;

use dsh_ui_prelude::{
    Locale,
    gpui::{
        AnyView, Context, FocusHandle, IntoElement, Render, SharedString, Window, div, prelude::*,
    },
};

use super::{Audit, Copy, Progress, State, boot_view};

impl EntryFailure {
    fn detail(&self) -> String {
        let status = match &self.state {
            State::Pending(waiting) if !waiting.is_empty() => {
                format!("pending: {}", waiting.join(", "))
            }
            State::Pending(_) => "pending".into(),
            State::Loading => "loading".into(),
            State::ImportFailed(Some(reason)) => format!("import failed: {reason}"),
            State::ImportFailed(None) => "import failed".into(),
            State::Failed(Some(reason)) => format!("failed: {reason}"),
            State::Failed(None) => "failed".into(),
            State::Disposed => "disposed".into(),
            State::Unloading => "unloading".into(),
            State::Active => "active".into(),
        };
        format!("{}: {status}", self.id)
    }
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
            self.progress.fail(
                failures
                    .iter()
                    .map(EntryFailure::detail)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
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
    pub fn for_locale(locale: Locale) -> Self {
        let (loading, failed) = match locale {
            Locale::En => ("Loading plugins…", "Failed to load plugins"),
            Locale::Zh => ("正在加载插件…", "插件加载失败"),
            Locale::Ja => (
                "プラグインを読み込み中…",
                "プラグインの読み込みに失敗しました",
            ),
            Locale::Es => (
                "Cargando complementos…",
                "No se pudieron cargar los complementos",
            ),
            Locale::Fr => (
                "Chargement des extensions…",
                "Impossible de charger les extensions",
            ),
            Locale::De => (
                "Plugins werden geladen…",
                "Plugins konnten nicht geladen werden",
            ),
            Locale::Ru => ("Загрузка плагинов…", "Не удалось загрузить плагины"),
            Locale::Pt => (
                "Carregando plugins…",
                "Não foi possível carregar os plugins",
            ),
        };
        Self {
            loading: loading.into(),
            failed: failed.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u143c::REQUIRED;

    #[test]
    fn replacement_rejects_old_loader_events_and_surfaces_optional_warning_at_quiescence() {
        let mut boot = Boot::default();
        let first = boot.begin([REQUIRED[0].into()]);
        let next = boot.begin([REQUIRED[0].into(), "optional".into()]);
        assert!(!boot.update(first, REQUIRED[0].into(), State::Active));
        assert_eq!(boot.finish(first), BootOutcome::Stale);
        assert!(boot.update(next, REQUIRED[0].into(), State::Active));
        assert!(boot.update(next, "optional".into(), State::ImportFailed(None)));
        assert!(boot.progress.failure.is_none());
        assert!(
            matches!(boot.finish(next), BootOutcome::Mounted(failures) if failures.len() == 1 && !failures[0].required)
        );
        assert!(!boot.update(next, "optional".into(), State::Active));
    }

    #[test]
    fn a_pending_required_entry_leaves_the_boot_failure_surface_mounted() {
        let mut boot = Boot::default();
        let attempt = boot.begin([REQUIRED[0].into()]);
        assert!(
            matches!(boot.finish(attempt), BootOutcome::Failed(failures) if failures[0].required)
        );
        assert!(boot.progress.failure.is_some());
    }
}
