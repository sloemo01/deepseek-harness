//! Official brand contributions and native home-decoration playback state.

use std::time::Duration;

pub use dsh_ui_prelude::FishLogo;

pub const MARK_SLOT: &str = "sidebar.brand.mark";
pub const NAME_SLOT: &str = "sidebar.brand.name";
pub const HERO_SLOT: &str = "conversation.hero.frame";
pub const FRAME_RATE: u32 = 24;
pub const RIPPLE_DURATION: Duration = Duration::from_millis(5700);
pub const ATLAS_FRAMES: usize = 137;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    Code,
    Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub fill: Fill,
}

pub fn sidebar_slots(profile: &str) -> Option<[&'static str; 2]> {
    (profile == "official").then_some([MARK_SLOT, NAME_SLOT])
}

#[derive(Default)]
pub struct HomeDecoration {
    hero: bool,
    started: Option<Duration>,
    fill: Fill,
}

impl HomeDecoration {
    pub fn set_hero(&mut self, hero: bool) {
        self.hero = hero;
        if !hero {
            self.started = None;
            self.fill = Fill::default();
        }
    }

    pub fn click(
        &mut self,
        now: Duration,
        primary: bool,
        blank: bool,
        selecting: bool,
        reduced_motion: bool,
    ) -> bool {
        if !self.hero
            || !primary
            || !blank
            || selecting
            || reduced_motion
            || self.frame(now).is_some()
        {
            return false;
        }
        self.fill = match self.fill {
            Fill::Code => Fill::Pixels,
            Fill::Pixels => Fill::Code,
        };
        self.started = Some(now);
        true
    }

    pub fn frame(&self, now: Duration) -> Option<Frame> {
        let elapsed = now.checked_sub(self.started?)?;
        (elapsed < RIPPLE_DURATION).then(|| Frame {
            index: (elapsed.as_nanos() * ATLAS_FRAMES as u128 / RIPPLE_DURATION.as_nanos())
                as usize,
            fill: self.fill,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_art_is_profile_gated_and_only_a_blank_home_click_plays() {
        assert_eq!(sidebar_slots("official"), Some([MARK_SLOT, NAME_SLOT]));
        assert!(sidebar_slots("dev").is_none());
        let mut art = HomeDecoration::default();
        assert!(!art.click(Duration::ZERO, true, true, false, false));
        art.set_hero(true);
        assert!(!art.click(Duration::ZERO, true, false, false, false));
        assert!(art.click(Duration::ZERO, true, true, false, false));
        assert!(!art.click(Duration::from_millis(500), true, true, false, false));
        assert_eq!(
            art.frame(Duration::from_millis(500)),
            Some(Frame {
                index: 12,
                fill: Fill::Pixels
            })
        );
        assert_eq!(art.frame(RIPPLE_DURATION), None);
        assert!(art.click(RIPPLE_DURATION, true, true, false, false));
        assert_eq!(
            art.frame(RIPPLE_DURATION),
            Some(Frame {
                index: 0,
                fill: Fill::Code
            })
        );
        art.set_hero(false);
        assert_eq!(art.frame(Duration::ZERO), None);
    }
}
