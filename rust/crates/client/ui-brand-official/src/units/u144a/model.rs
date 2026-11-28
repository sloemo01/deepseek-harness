//! Platform-neutral home-whale geometry, timing, click classification, and lettering layout.

use std::time::Duration;

use crate::units::u144a::artwork::{ATLAS, WhaleArtwork};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    Code,
    Pixels,
}

impl Fill {
    pub fn next(self) -> Self {
        match self {
            Self::Code => Self::Pixels,
            Self::Pixels => Self::Code,
        }
    }
}

/// One visible animation frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackFrame {
    pub index: usize,
    pub fill: Fill,
    pub progress: f32,
    pub fade: f32,
}

/// Exact canvas geometry derived by the browser renderer's resize path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneLayout {
    pub width: f32,
    pub height: f32,
    pub backing_width: u32,
    pub backing_height: u32,
    pub scale_factor: f32,
    pub scene_width: f32,
    pub scene_height: f32,
    pub left: f32,
    pub top: f32,
}

impl SceneLayout {
    pub fn new(width: f32, height: f32, device_pixel_ratio: f32) -> Self {
        let scale_factor = device_pixel_ratio.min(2.0);
        let backing_width = (width * scale_factor).round().max(0.0) as u32;
        let backing_height = (height * scale_factor).round().max(0.0) as u32;
        let scene_width = (width * 0.94).max(720.0).min(height * 1.6).min(1120.0) * 1.12;
        let scene_height = scene_width * ATLAS.height as f32 / ATLAS.width as f32;
        let left = (width - scene_width) / 2.0;
        let top = height * 0.43 - scene_height / 2.0;
        Self {
            width,
            height,
            backing_width,
            backing_height,
            scale_factor,
            scene_width,
            scene_height,
            left,
            top,
        }
    }

    pub fn drawable(self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

/// Browser-independent form of `isBlankClick`. The host supplies facts normally derived from the
/// event target, the frame subtree, and the document selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlankClickInput {
    pub primary: bool,
    pub inside_frame: bool,
    pub control_target: bool,
    pub selection_inside_frame: bool,
}

impl BlankClickInput {
    pub const BLANK: Self = Self {
        primary: true,
        inside_frame: true,
        control_target: false,
        selection_inside_frame: false,
    };

    pub fn is_blank(self) -> bool {
        self.primary && self.inside_frame && !self.control_target && !self.selection_inside_frame
    }
}

/// Deterministic playback state shared by tests and the native render adapter.
#[derive(Clone, Debug)]
pub struct Playback {
    artwork: WhaleArtwork,
    started: Option<Duration>,
    fill: Fill,
    failed: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Self::new(crate::units::u144a::artwork::WHALE_ARTWORK)
    }
}

impl Playback {
    pub fn new(artwork: WhaleArtwork) -> Self {
        Self {
            artwork,
            started: None,
            fill: Fill::Code,
            failed: false,
        }
    }

    pub fn fill(&self) -> Fill {
        self.fill
    }

    pub fn is_playing(&self) -> bool {
        self.started.is_some()
    }

    pub fn fail(&mut self) {
        self.failed = true;
        self.stop();
    }

    pub fn stop(&mut self) {
        self.started = None;
    }

    /// Request one playback. As in the browser handle, an active animation is never interrupted.
    pub fn play(&mut self, now: Duration, eligible: bool) -> bool {
        if self.failed || !eligible || self.started.is_some() {
            return false;
        }
        self.fill = self.fill.next();
        self.started = Some(now);
        true
    }

    pub fn frame(&self, now: Duration) -> Option<PlaybackFrame> {
        let started = self.started?;
        let elapsed = now.checked_sub(started)?;
        playback_frame_at(started, now, self.fill, self.artwork)
            .filter(|_| elapsed < self.artwork.ripple_duration)
    }
}

/// Compute the exact visible frame at an unthrottled timestamp.
pub fn playback_frame_at(
    started: Duration,
    now: Duration,
    fill: Fill,
    artwork: WhaleArtwork,
) -> Option<PlaybackFrame> {
    let elapsed = now.checked_sub(started)?;
    if elapsed >= artwork.ripple_duration {
        return None;
    }
    let progress = elapsed.as_secs_f32() / artwork.ripple_duration.as_secs_f32();
    let index = (progress * ATLAS.frames as f32).floor() as usize;
    let fade = (progress * 15.0).min(1.0).min((1.0 - progress) * 10.0);
    Some(PlaybackFrame {
        index: index.min(ATLAS.frames - 1),
        fill,
        progress,
        fade,
    })
}

/// The browser redraw gate: repaint when `now - last + 0.5ms` reaches the artwork frame interval.
pub fn redraw_due(last: Duration, now: Duration, frame_rate: u32) -> bool {
    let interval = Duration::from_secs_f64(1.0 / f64::from(frame_rate));
    now.saturating_sub(last) + Duration::from_micros(500) >= interval
}

/// One positioned authored phrase in the code-lettering cache.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeWord {
    pub text: &'static str,
    pub x: f32,
    pub y: f32,
    pub room: f32,
    pub alpha: f32,
}

/// Deterministic lettering layout for one scene width.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLayout {
    pub width: f32,
    pub height: f32,
    pub words: Vec<CodeWord>,
}

impl CodeLayout {
    /// Reproduce the Canvas backing-store lettering pass. `measure` is supplied by the host text
    /// system and must return the same advance width that will be used to paint the phrase.
    pub fn new(artwork: WhaleArtwork, width: f32, mut measure: impl FnMut(&str) -> f32) -> Self {
        let height = width * ATLAS.height as f32 / ATLAS.width as f32;
        let mut seed = 0x9e37_79b9_u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from(seed) / 4_294_967_296.0
        };
        let mut words = Vec::new();
        let mut y = artwork.font_size;
        while y < height {
            let mut x = -random() * artwork.font_size * 10.0;
            while x < width {
                let text = artwork.phrases[(random() * artwork.phrases.len() as f32) as usize];
                let room = measure(text);
                let alpha = 0.65 + random() * 0.35;
                words.push(CodeWord {
                    text,
                    x,
                    y,
                    room,
                    alpha,
                });
                x += room + artwork.font_size * (0.35 + random() * 0.65);
            }
            y += artwork.font_size * 1.2;
        }
        Self {
            width,
            height,
            words,
        }
    }
}

/// A complete source-order phrase inventory, useful for comparing generated lettering without a
/// text system.
pub fn code_layout_uses_only_authored_phrases(layout: &CodeLayout, artwork: WhaleArtwork) -> bool {
    layout
        .words
        .iter()
        .all(|word| artwork.phrases.contains(&word.text))
}

/// Slot and registration identifiers mirrored from the browser composition.
pub const MARK_SLOT: &str = "sidebar.brand.mark";
pub const NAME_SLOT: &str = "sidebar.brand.name";
pub const HERO_SLOT: &str = "conversation.hero.frame";
pub const PIXEL_WHALE_ID: &str = "pixel-whale";
pub const INJECTED_SERVICES: &[&str] = &["slots"];
/// Exact client plugin injection declaration.
pub const INJECT: &[&str] = INJECTED_SERVICES;

/// Sidebar brand occupants exist only in an official build; the home frame layer is profile-independent.
pub fn sidebar_slots(profile: &str) -> Option<[&'static str; 2]> {
    (profile == "official").then_some([MARK_SLOT, NAME_SLOT])
}

pub fn hero_registration_id() -> &'static str {
    PIXEL_WHALE_ID
}

/// Plugin metadata translations shipped in the package locale files.
pub fn plugin_metadata(locale: &str) -> (&'static str, Option<&'static str>) {
    match locale {
        "de" => (
            "DeepSeek Markendarstellung",
            Some("Zeigen Sie offizielle Markenelemente an Orten wie der App-Seitenleiste an."),
        ),
        "es" => (
            "DeepSeek Visualización de marca",
            Some(
                "Muestre elementos oficiales de la marca en lugares como la barra lateral de la aplicación.",
            ),
        ),
        "fr" => (
            "DeepSeek Affichage de la marque",
            Some(
                "Affichez les éléments officiels de la marque dans des endroits tels que la barre latérale de l'application.",
            ),
        ),
        "ja" => (
            "DeepSeek ブランド表示",
            Some("アプリのサイドバーなどに公式ブランドの要素を表示します。"),
        ),
        "pt" => (
            "DeepSeek Exibição da marca",
            Some("Exiba elementos oficiais da marca em locais como a barra lateral do aplicativo."),
        ),
        "ru" => (
            "DeepSeek Дисплей бренда",
            Some(
                "Отображайте официальные элементы бренда в таких местах, как боковая панель приложения.",
            ),
        ),
        "zh" => (
            "DeepSeek 品牌展示",
            Some("在应用侧栏等位置展示官方品牌元素。"),
        ),
        _ => ("ui-brand-official", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u144a::artwork::WHALE_ARTWORK;

    #[test]
    fn scene_geometry_matches_the_browser_formulae() {
        let layout = SceneLayout::new(390.0, 900.0, 3.0);
        assert_eq!(layout.scale_factor, 2.0);
        assert_eq!(layout.backing_width, 780);
        assert_eq!(layout.scene_width, 806.4);
        assert!(layout.left < 0.0);
        assert_eq!(layout.scene_height, layout.scene_width * 108.0 / 192.0);
    }

    #[test]
    fn playback_alternates_only_after_completion_and_never_interrupts() {
        let mut playback = Playback::default();
        assert!(playback.play(Duration::ZERO, true));
        assert!(!playback.play(Duration::from_millis(500), true));
        let frame = playback.frame(Duration::from_millis(500)).unwrap();
        assert_eq!(frame.index, 12);
        assert_eq!(frame.fill, Fill::Pixels);
        assert!(playback.frame(Duration::from_millis(5700)).is_none());
        assert!(playback.play(Duration::from_millis(5700), true));
        assert_eq!(
            playback.frame(Duration::from_millis(5700)).unwrap().fill,
            Fill::Code
        );
    }

    #[test]
    fn blank_click_facts_match_the_frame_contract() {
        assert!(BlankClickInput::BLANK.is_blank());
        assert!(
            !BlankClickInput {
                primary: false,
                ..BlankClickInput::BLANK
            }
            .is_blank()
        );
        assert!(
            !BlankClickInput {
                inside_frame: false,
                ..BlankClickInput::BLANK
            }
            .is_blank()
        );
        assert!(
            !BlankClickInput {
                control_target: true,
                ..BlankClickInput::BLANK
            }
            .is_blank()
        );
        assert!(
            !BlankClickInput {
                selection_inside_frame: true,
                ..BlankClickInput::BLANK
            }
            .is_blank()
        );
    }

    #[test]
    fn code_layout_is_deterministic_and_uses_only_authored_phrases() {
        let measure = |text: &str| text.len() as f32 * 4.2;
        let a = CodeLayout::new(WHALE_ARTWORK, 900.0, measure);
        let b = CodeLayout::new(WHALE_ARTWORK, 900.0, measure);
        assert_eq!(a, b);
        assert!(!a.words.is_empty());
        assert!(code_layout_uses_only_authored_phrases(&a, WHALE_ARTWORK));
        assert!(a.words.iter().all(|w| (0.65..=1.0).contains(&w.alpha)));
    }
}
