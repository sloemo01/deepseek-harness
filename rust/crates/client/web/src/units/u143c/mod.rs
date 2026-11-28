//! Native startup status and fallback view before feature activation.

use std::{collections::BTreeSet, f32::consts::TAU, time::Duration};

use dsh_ui_prelude::gpui::{
    Div, FontWeight, Hsla, PathBuilder, SharedString, Window, canvas, div, point, prelude::*, px,
    rgb, rgba,
};

const REQUIRED: &[&str] = &[
    "@deepseek-ai/dsh-client-modules",
    "@deepseek-ai/dsh-api-session-controller",
    "@deepseek-ai/dsh-client-ui-renderer",
    "@deepseek-ai/dsh-client-ui-layout",
    "@deepseek-ai/dsh-client-ui-session",
    "@deepseek-ai/dsh-client-ui-session-status",
    "@deepseek-ai/dsh-client-ui-chat",
    "@deepseek-ai/dsh-client-ui-sidebar",
];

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

#[derive(Default)]
pub struct Progress {
    entries: Vec<(String, State)>,
    active_once: BTreeSet<String>,
    failure: Option<String>,
}

impl Progress {
    pub fn for_roster(ids: impl IntoIterator<Item = String>) -> Self {
        let mut result = Self::default();
        for id in ids {
            result.update(id, State::Loading);
        }
        result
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

    pub fn arc_degrees(&self) -> u16 {
        if self.entries.is_empty() {
            return 72;
        }
        (72. + (self.active_once.len() as f64 / self.entries.len() as f64) * 216.).round() as u16
    }

    pub fn audit(&self) -> Audit<'_> {
        let failures: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, state)| *state != State::Active)
            .map(|(id, state)| Failure {
                id,
                state,
                required: REQUIRED.contains(&id.as_str()),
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

pub struct Copy {
    pub loading: SharedString,
    pub failed: SharedString,
}

pub fn boot_view(
    progress: &Progress,
    copy: &Copy,
    dark: bool,
    elapsed: Duration,
    reduced_motion: bool,
    code_family: SharedString,
    window: &mut Window,
) -> Div {
    let (background, label, secondary, tertiary, track) = if dark {
        (
            rgb(0x151517),
            rgb(0xf9fafb),
            rgb(0xcfd3d6),
            rgb(0xadb2b8),
            rgba(0xffffff1f),
        )
    } else {
        (
            rgb(0xffffff),
            rgb(0x0f1115),
            rgb(0x61666b),
            rgb(0x81858c),
            rgba(0x0000001a),
        )
    };
    let failed: Vec<_> = progress
        .entries
        .iter()
        .filter_map(|(id, state)| {
            matches!(state, State::Failed(_) | State::ImportFailed(_)).then_some(id.as_str())
        })
        .collect();
    let card = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(16.))
        .max_w_full()
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(label)
                .child("HARNESS"),
        );
    let card = if failed.is_empty() && progress.failure.is_none() {
        if !reduced_motion {
            window.request_animation_frame();
        }
        let offset = if reduced_motion {
            0.
        } else {
            (elapsed.as_secs_f64() / 0.8).fract() as f32 * TAU
        };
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
    } else {
        let items = failed
            .into_iter()
            .chain(progress.failure.as_deref())
            .map(|item| {
                div()
                    .font_family(code_family.clone())
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(secondary)
                    .child(SharedString::from(item.to_owned()))
            });
        card.child(
            div()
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
                .children(items),
        )
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.))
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
    fn inactive_optional_entries_warn_but_an_inactive_required_entry_prevents_boot() {
        let mut progress = Progress::for_roster(["optional".to_owned(), REQUIRED[0].to_owned()]);
        assert_eq!(progress.arc_degrees(), 72);
        progress.update(REQUIRED[0].to_owned(), State::Active);
        assert_eq!(progress.arc_degrees(), 180);
        progress.update(
            "optional".to_owned(),
            State::ImportFailed(Some("missing".into())),
        );
        assert!(matches!(progress.audit(), Audit::Warning(failures) if failures.len() == 1));
        progress.update(REQUIRED[0].to_owned(), State::Failed(None));
        assert_eq!(progress.arc_degrees(), 180);
        assert!(
            matches!(progress.audit(), Audit::Fatal(failures) if failures.iter().any(|failure| failure.required))
        );
    }
}
