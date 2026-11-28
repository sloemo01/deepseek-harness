//! Input state machines: IME composition lifetime, automatic-focus ring
//! suppression, mobile-device detection, and clipboard-copy feedback.

/// Composition lifetime for local keyboard handlers, including a late closing
/// keydown (`keyboard-composition.ts`).
///
/// The browser hook listens for compositionstart/compositionend/keyup/blur;
/// the native port keeps the exact same state machine, fed by the shell's
/// input events. `guards` is the event guard: true while the key event belongs
/// to a composition and must not trigger local keyboard handling.
#[derive(Debug, Default)]
pub struct CompositionGuard {
    composing: bool,
    ended: bool,
}

/// Input events feeding [`CompositionGuard`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositionEvent {
    Start,
    End,
    KeyUp,
    WindowBlur,
}

impl CompositionGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, event: CompositionEvent) {
        match event {
            CompositionEvent::Start => self.composing = true,
            CompositionEvent::End => {
                self.composing = false;
                self.ended = true;
            }
            CompositionEvent::KeyUp => self.ended = false,
            CompositionEvent::WindowBlur => {
                self.composing = false;
                self.ended = false;
            }
        }
    }

    /// The event guard: true while composing, just after the composition end
    /// (the late closing keydown), while the platform reports an in-progress
    /// composition, or for the legacy IME keyCode 229. The `ended` latch is
    /// consumed by the first guarded-or-not key event, exactly like the
    /// browser hook.
    ///
    /// * `is_composing` — the key event's own `isComposing` flag.
    /// * `key_code_229` — the event carries the legacy IME keyCode 229.
    pub fn guards(&mut self, is_composing: bool, key_code_229: bool) -> bool {
        let guarded = self.composing || self.ended || is_composing || key_code_229;
        self.ended = false;
        guarded
    }
}

/// Identify iOS and Android phones and tablets from browser device information.
///
/// MacIntel with multiple touch points identifies desktop-mode iPads
/// (`focus.ts`).
pub fn is_mobile_device(user_agent: &str, platform: &str, max_touch_points: u32) -> bool {
    let ua = user_agent.to_ascii_lowercase();
    ua.contains("android")
        || ua.contains("iphone")
        || ua.contains("ipad")
        || ua.contains("ipod")
        || (platform == "MacIntel" && max_touch_points > 1)
}

/// Navigation keys restoring normal focus styling (`focus.ts`).
pub const NAVIGATION_KEYS: [&str; 7] = [
    "Tab",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Home",
    "End",
];

/// Automatic-focus ring suppression (`focusWithoutRing`): while active the
/// control paints no focus ring; a navigation keypress (without modifiers and
/// outside composition) or blur restores normal styling.
#[derive(Debug, Default)]
pub struct AutomaticFocus {
    active: bool,
}

impl AutomaticFocus {
    /// Arm suppression for a control receiving automatic focus.
    pub fn activate(&mut self) {
        self.active = true;
    }

    /// Whether the focus ring is currently suppressed.
    pub fn suppressed(&self) -> bool {
        self.active
    }

    /// Blur always restores normal focus styling.
    pub fn blur(&mut self) {
        self.active = false;
    }

    /// A keydown restores styling when it is an unmodified navigation key
    /// outside IME composition; returns whether the key was such a key.
    pub fn keydown(
        &mut self,
        key: &str,
        is_composing: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
    ) -> bool {
        let navigate = !is_composing && !ctrl && !alt && !meta && NAVIGATION_KEYS.contains(&key);
        if navigate {
            self.active = false;
        }
        navigate
    }
}

/// Clipboard-write feedback state machine (`use-clipboard-copy.ts`).
///
/// The shell drives the asynchronous write; this owns the exact pending/copied
/// lifecycle: an accepted write shows success for one second, repeat gestures
/// during write or success are ignored, and unmounting (epoch bump) cancels
/// late feedback.
#[derive(Debug, Default)]
pub struct ClipboardCopy {
    copied: bool,
    pending: bool,
    epoch: u64,
}

/// The result of an attempted clipboard write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyOutcome {
    /// The write was accepted; show success for one second.
    Accepted,
    /// The write failed; nothing is displayed.
    Failed,
    /// The write settled after unmount or a newer epoch; drop it.
    Stale,
}

impl ClipboardCopy {
    pub fn new() -> Self {
        Self::default()
    }

    /// True for one second after an accepted clipboard write.
    pub fn copied(&self) -> bool {
        self.copied
    }

    /// Whether a write is in flight.
    pub fn pending(&self) -> bool {
        self.pending
    }

    /// Begin a write unless one is active or success is showing; returns the
    /// epoch token the settlement must present back, or `None` when the
    /// gesture is ignored.
    pub fn begin(&mut self) -> Option<u64> {
        if self.copied || self.pending {
            return None;
        }
        self.pending = true;
        Some(self.epoch)
    }

    /// Settle a write started with [`begin`](Self::begin).
    pub fn settle(&mut self, epoch: u64, ok: bool) -> CopyOutcome {
        if epoch != self.epoch {
            return CopyOutcome::Stale;
        }
        self.pending = false;
        if !ok {
            return CopyOutcome::Failed;
        }
        self.copied = true;
        CopyOutcome::Accepted
    }

    /// End the one-second success indication.
    pub fn reset_copied(&mut self) {
        self.copied = false;
    }

    /// Unmount: pending writes settle as stale and timers are cancelled.
    pub fn unmount(&mut self) {
        self.epoch += 1;
        self.pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_guards_the_late_closing_keydown_until_consumed() {
        let mut guard = CompositionGuard::new();
        assert!(!guard.guards(false, false));
        guard.feed(CompositionEvent::Start);
        assert!(guard.guards(false, false));
        // The first guard check inside composition also consumes `ended`, but
        // composing is still true so it stays guarded.
        assert!(guard.guards(false, false));
        guard.feed(CompositionEvent::End);
        assert!(guard.guards(false, false));
        // The latch is consumed even though the event was guarded.
        assert!(!guard.guards(false, false));
        // isComposing and keyCode 229 guard independently.
        assert!(guard.guards(true, false));
        assert!(guard.guards(false, true));
        guard.feed(CompositionEvent::Start);
        guard.feed(CompositionEvent::End);
        guard.feed(CompositionEvent::KeyUp);
        assert!(!guard.guards(false, false));
        guard.feed(CompositionEvent::Start);
        guard.feed(CompositionEvent::WindowBlur);
        assert!(!guard.guards(false, false));
    }

    #[test]
    fn mobile_detection_matches_oracle_cases() {
        assert!(is_mobile_device(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
            "iPhone",
            5
        ));
        assert!(is_mobile_device(
            "mozilla/5.0 (linux; android 14)",
            "Linux armv81",
            5
        ));
        // Desktop-mode iPad: MacIntel with touch.
        assert!(is_mobile_device(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X)",
            "MacIntel",
            5
        ));
        assert!(!is_mobile_device(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X)",
            "MacIntel",
            0
        ));
        assert!(!is_mobile_device(
            "Mozilla/5.0 (X11; Linux x86_64)",
            "Linux x86_64",
            0
        ));
    }

    #[test]
    fn automatic_focus_releases_on_navigation_keys_and_blur() {
        let mut focus = AutomaticFocus::default();
        focus.activate();
        assert!(focus.suppressed());
        // Unmodified navigation keys release.
        assert!(focus.keydown("a", false, false, false, false) == false);
        assert!(focus.suppressed());
        assert!(focus.keydown("Tab", false, false, false, false));
        assert!(!focus.suppressed());
        focus.activate();
        // Modified or composing navigation keys do not release.
        assert!(!focus.keydown("Tab", true, false, false, false));
        assert!(!focus.keydown("Tab", false, true, false, false));
        assert!(focus.suppressed());
        focus.blur();
        assert!(!focus.suppressed());
    }

    #[test]
    fn clipboard_copy_ignores_repeat_gestures_and_drops_stale_writes() {
        let mut copy = ClipboardCopy::new();
        let first = copy.begin();
        assert!(first.is_some());
        // Repeat gestures during the write are ignored.
        assert!(copy.begin().is_none());
        assert_eq!(copy.settle(first.unwrap(), true), CopyOutcome::Accepted);
        assert!(copy.copied());
        // Repeat gestures during success are ignored.
        assert!(copy.begin().is_none());
        copy.reset_copied();
        assert!(!copy.copied());
        // Failed writes show nothing.
        let second = copy.begin().unwrap();
        assert_eq!(copy.settle(second, false), CopyOutcome::Failed);
        assert!(!copy.copied());
        // Unmount makes in-flight writes stale.
        let third = copy.begin().unwrap();
        copy.unmount();
        assert_eq!(copy.settle(third, true), CopyOutcome::Stale);
        assert!(!copy.copied());
        assert!(!copy.pending());
    }
}
