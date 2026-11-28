//! Composer keymap behavior (`input/editor/keymap.ts`) adapted to the native
//! editor runtime. Menu arbitration, IME guards, prompt recall, quote-boundary
//! movement, Enter submission, and paste routing preserve the oracle's gesture
//! decisions; visual-line movement is returned as an explicit native adapter
//! action because only the GPUI text layout knows line breaks.

use crate::units::u117a::draft::utf16_len;
use crate::units::u117a::draft_editor::{ArbitrateKey, ArbitrateOutcome, EditSelection};

use super::runtime::{ComposerNode, DraftEditorRuntime};

/// Keyboard event facts trusted by a keydown handler.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerKeyboardEvent {
    pub key: String,
    /// Legacy DOM `keyCode`; 229 is the IME-composition signal.
    pub key_code: u32,
    pub is_composing: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub alt_graph: bool,
    pub repeat: bool,
}

impl ComposerKeyboardEvent {
    pub fn key(key: &str) -> Self {
        Self {
            key: key.into(),
            ..Self::default()
        }
    }
}

/// Composition state a keydown can trust.
pub fn is_composing_event(
    event: &ComposerKeyboardEvent,
    recently_composing: impl FnOnce() -> bool,
) -> bool {
    event.is_composing || event.key_code == 229 || recently_composing()
}

/// Native equivalent of the Apple-platform navigator test.
pub fn is_apple_platform() -> bool {
    matches!(std::env::consts::OS, "macos" | "ios")
}

/// File payload extracted by the paste/drop adapter. Directory membership is
/// carried separately exactly as the browser clipboard-entry API supplies it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PastedFile {
    pub id: String,
    pub name: String,
    pub media_type: String,
}

/// Clipboard payload routed by the composer paste command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerPastePayload {
    pub files: Vec<PastedFile>,
    /// File ids known to identify directories; empty means no metadata, not
    /// necessarily an empty directory set.
    pub directories: std::collections::BTreeSet<String>,
    pub text: String,
}

/// The bar-supplied behavior behind each intercepted gesture.
pub trait ComposerKeymapHandlers {
    fn arbitrate(&mut self, key: ArbitrateKey, composing: bool) -> ArbitrateOutcome;
    fn space(&mut self) -> bool;
    fn dismiss_popup(&mut self);
    fn recall_history(&mut self, direction: RecallDirection) -> bool;
    fn can_submit(&mut self) -> bool;
    fn submit(&mut self, accelerated: bool);
    fn intake_files(
        &mut self,
        files: &[PastedFile],
        directories: Option<&std::collections::BTreeSet<String>>,
    );
    fn paste_text(&mut self, text: &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecallDirection {
    Older,
    Newer,
}

/// Result of one key/paste command. `Consumed` mirrors a Lexical handler
/// returning true; `prevent_default` records the DOM/event default decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeymapDisposition {
    Pass,
    Consumed {
        prevent_default: bool,
    },
    /// The native text layout must move/extend to its visual line boundary.
    ModifyLineBoundary {
        backward: bool,
        extend: bool,
    },
}

/// Stateful composer keymap. The composition guard remains true through
/// composition and for ten milliseconds after compositionend (Safari's late
/// closing keydown), exactly as the browser implementation.
pub struct ComposerKeymap {
    composing: bool,
    composing_until_ms: u64,
    apple_platform: bool,
}

impl Default for ComposerKeymap {
    fn default() -> Self {
        Self::new()
    }
}

impl ComposerKeymap {
    pub fn new() -> Self {
        Self {
            composing: false,
            composing_until_ms: 0,
            apple_platform: is_apple_platform(),
        }
    }

    pub fn with_platform(apple_platform: bool) -> Self {
        Self {
            apple_platform,
            ..Self::new()
        }
    }

    pub fn note_composition_start(&mut self) {
        self.composing = true;
    }

    pub fn note_composition_end(&mut self, now_ms: u64) {
        self.composing = false;
        self.composing_until_ms = now_ms.saturating_add(10);
    }

    pub fn note_root_swap(&mut self) {
        self.composing = false;
        self.composing_until_ms = 0;
    }

    pub fn recently_composing_at(&self, now_ms: u64) -> bool {
        self.composing || now_ms < self.composing_until_ms
    }

    /// Whether the root suppresses placeholder presentation while native or
    /// reconciled composition text is active.
    pub fn composer_composing(&self, editor_is_composing: bool) -> bool {
        self.composing || editor_is_composing
    }

    fn event_composing(&self, event: &ComposerKeyboardEvent, now_ms: u64) -> bool {
        is_composing_event(event, || self.recently_composing_at(now_ms))
    }

    fn arrow(
        &mut self,
        key: ArbitrateKey,
        event: Option<&ComposerKeyboardEvent>,
        now_ms: u64,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        let composing = event.is_some_and(|event| self.event_composing(event, now_ms));
        if handlers.arbitrate(key, composing) != ArbitrateOutcome::Pass {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        KeymapDisposition::Pass
    }

    /// Up/down first arbitrate an open menu, then offer unmodified draft-end
    /// prompt recall.
    pub fn handle_arrow(
        &mut self,
        up: bool,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
        editor: &DraftEditorRuntime,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        let key = if up {
            ArbitrateKey::Up
        } else {
            ArbitrateKey::Down
        };
        if self.arrow(key, Some(event), now_ms, handlers) != KeymapDisposition::Pass {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        if self.event_composing(event, now_ms)
            || event.shift
            || event.alt
            || event.ctrl
            || event.meta
        {
            return KeymapDisposition::Pass;
        }
        if !caret_at_draft_end(editor) {
            return KeymapDisposition::Pass;
        }
        if !handlers.recall_history(if up {
            RecallDirection::Older
        } else {
            RecallDirection::Newer
        }) {
            return KeymapDisposition::Pass;
        }
        KeymapDisposition::Consumed {
            prevent_default: true,
        }
    }

    /// Tab settles a highlighted completion and passes without one; Shift+Tab
    /// uses the menu's `tabBack` arbitration.
    pub fn handle_tab(
        &mut self,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        self.arrow(
            if event.shift {
                ArbitrateKey::TabBack
            } else {
                ArbitrateKey::Tab
            },
            Some(event),
            now_ms,
            handlers,
        )
    }

    /// Escape closes overlay chrome first, then arbitration decides whether
    /// the open menu consumes the key. Claimed input does not release here.
    pub fn handle_escape(
        &mut self,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        handlers.dismiss_popup();
        if handlers.arbitrate(ArbitrateKey::Escape, self.event_composing(event, now_ms))
            == ArbitrateOutcome::Consumed
        {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        KeymapDisposition::Pass
    }

    /// Space adjudication; composition-closing spaces never adjudicate.
    pub fn handle_space(
        &mut self,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        if self.event_composing(event, now_ms) {
            return KeymapDisposition::Pass;
        }
        if handlers.space() {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        KeymapDisposition::Pass
    }

    /// Enter submit/menu gesture with the oracle's complete modifier and IME matrix.
    pub fn handle_enter(
        &mut self,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        if event.alt
            || event.alt_graph
            || (event.ctrl && event.meta)
            || (event.shift && (event.ctrl || event.meta))
        {
            // Stops Lexical's fallback line break but leaves the DOM event for
            // application shortcuts; the native adapter observes the same split.
            return KeymapDisposition::Consumed {
                prevent_default: false,
            };
        }
        if event.shift {
            return KeymapDisposition::Pass;
        }
        if self.event_composing(event, now_ms) {
            return KeymapDisposition::Consumed {
                prevent_default: false,
            };
        }
        if handlers.arbitrate(ArbitrateKey::Enter, false) != ArbitrateOutcome::Pass {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        if event.repeat {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        if !handlers.can_submit() {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        handlers.submit(event.ctrl || event.meta);
        KeymapDisposition::Consumed {
            prevent_default: true,
        }
    }

    /// Paste routing: files are always offered to intake first; text suppresses
    /// the default and uses the shell sanitizer, while file-only paste is consumed.
    pub fn handle_paste(
        &mut self,
        payload: Option<&ComposerPastePayload>,
        handlers: &mut dyn ComposerKeymapHandlers,
    ) -> KeymapDisposition {
        let Some(payload) = payload else {
            return KeymapDisposition::Pass;
        };
        if !payload.files.is_empty() {
            handlers.intake_files(
                &payload.files,
                (!payload.directories.is_empty()).then_some(&payload.directories),
            );
        }
        if payload.text.is_empty() {
            return if payload.files.is_empty() {
                KeymapDisposition::Pass
            } else {
                KeymapDisposition::Consumed {
                    prevent_default: true,
                }
            };
        }
        handlers.paste_text(&payload.text);
        KeymapDisposition::Consumed {
            prevent_default: true,
        }
    }

    /// Home/End behavior. On Apple platforms the composer intercepts document
    /// scrolling and delegates visual-line movement to the native text layout.
    pub fn move_to_line_boundary(
        &mut self,
        editor: &mut DraftEditorRuntime,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
    ) -> KeymapDisposition {
        if event.key != "Home" && event.key != "End" {
            return KeymapDisposition::Pass;
        }
        if !self.apple_platform
            || event.ctrl
            || event.meta
            || event.alt
            || self.event_composing(event, now_ms)
        {
            return KeymapDisposition::Pass;
        }
        if event.key == "End" && !event.shift && move_past_quote(editor, None) {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        KeymapDisposition::ModifyLineBoundary {
            backward: event.key == "Home",
            extend: event.shift,
        }
    }

    /// Apple Ctrl+A path that moves before an adjacent line-leading quote.
    pub fn handle_key_down(
        &mut self,
        editor: &mut DraftEditorRuntime,
        event: &ComposerKeyboardEvent,
        now_ms: u64,
    ) -> KeymapDisposition {
        let boundary = self.move_to_line_boundary(editor, event, now_ms);
        if boundary != KeymapDisposition::Pass {
            return boundary;
        }
        if !self.apple_platform || !event.ctrl || event.meta || event.alt || event.shift {
            return KeymapDisposition::Pass;
        }
        if event.key.eq_ignore_ascii_case("a") && move_before_quote(editor, false) {
            return KeymapDisposition::Consumed {
                prevent_default: true,
            };
        }
        KeymapDisposition::Pass
    }

    /// Apple Cmd+Right path ending immediately before a quote.
    pub fn handle_move_to_end(
        &mut self,
        editor: &mut DraftEditorRuntime,
        event: &ComposerKeyboardEvent,
    ) -> KeymapDisposition {
        if !self.apple_platform
            || event.key != "ArrowRight"
            || !event.meta
            || event.ctrl
            || event.alt
            || event.shift
        {
            return KeymapDisposition::Pass;
        }
        if move_past_quote(editor, None) {
            KeymapDisposition::Consumed {
                prevent_default: true,
            }
        } else {
            KeymapDisposition::Pass
        }
    }
}

/// Whether the collapsed caret sits at the end of the draft.
pub fn caret_at_draft_end(editor: &DraftEditorRuntime) -> bool {
    editor.projection().caret == Some(utf16_len(&editor.projection().detect_text))
}

fn quote_index_at_boundary(editor: &DraftEditorRuntime, backward: bool) -> Option<usize> {
    let caret = editor.projection().caret?;
    editor.segments().iter().find_map(|segment| {
        if !segment.atomic || !matches!(&editor.nodes()[segment.node_index], ComposerNode::Quote(_))
        {
            return None;
        }
        let boundary = if backward {
            segment.detect_start + segment.detect_len == caret
        } else {
            segment.detect_start == caret
        };
        boundary.then_some(segment.node_index)
    })
}

/// Find an atomic quote immediately beside the collapsed caret.
pub fn adjacent_quote(editor: &DraftEditorRuntime, backward: bool) -> Option<usize> {
    quote_index_at_boundary(editor, backward)
}

/// Find the first quote in a contiguous line-leading quote run before the caret.
pub fn line_leading_quote_before_selection(editor: &DraftEditorRuntime) -> Option<usize> {
    let mut quote = adjacent_quote(editor, true)?;
    let mut index = quote;
    while index > 0 {
        match &editor.nodes()[index - 1] {
            ComposerNode::Quote(_) => {
                quote = index - 1;
                index -= 1;
            }
            ComposerNode::Text(text) => {
                if let Some(last_break) = text.rfind('\n') {
                    return if text[last_break + 1..].is_empty() {
                        Some(quote)
                    } else {
                        None
                    };
                }
                if !text.trim().is_empty() {
                    return None;
                }
                if index < 2 || !matches!(&editor.nodes()[index - 2], ComposerNode::Quote(_)) {
                    return None;
                }
                quote = index - 2;
                index -= 2;
            }
            ComposerNode::Reference(_) | ComposerNode::Command(_) => return None,
        }
    }
    Some(quote)
}

/// Put the caret before an adjacent line-leading quote.
pub fn move_before_quote(editor: &mut DraftEditorRuntime, shift: bool) -> bool {
    if shift {
        return false;
    }
    let Some(index) = line_leading_quote_before_selection(editor) else {
        return false;
    };
    let segment = editor
        .segments()
        .into_iter()
        .find(|segment| segment.node_index == index);
    let Some(segment) = segment else { return false };
    editor.select_detect_span(EditSelection {
        start: segment.detect_start,
        end: segment.detect_start,
    })
}

/// Move from immediately before a quote to the end of its hard line.
pub fn move_past_quote(
    editor: &mut DraftEditorRuntime,
    _event: Option<&ComposerKeyboardEvent>,
) -> bool {
    let Some(index) = adjacent_quote(editor, false) else {
        return false;
    };
    let segments = editor.segments();
    let Some(quote_segment) = segments
        .iter()
        .find(|segment| segment.node_index == index)
        .copied()
    else {
        return false;
    };
    let mut position = quote_segment.detect_start + quote_segment.detect_len;
    for node in editor.nodes().iter().skip(index + 1) {
        match node {
            ComposerNode::Text(text) => {
                if let Some(relative_break) = text.find('\n') {
                    let break_at = position + utf16_len(&text[..relative_break]);
                    return editor.select_detect_span(EditSelection {
                        start: break_at,
                        end: break_at,
                    });
                }
                position += utf16_len(text);
            }
            ComposerNode::Reference(_) | ComposerNode::Command(_) | ComposerNode::Quote(_) => {
                position += 1;
            }
        }
    }
    let end = utf16_len(&editor.projection().detect_text);
    editor.select_detect_span(EditSelection { start: end, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Handlers {
        outcome: ArbitrateOutcome,
        submitted: Option<bool>,
        recalled: Vec<RecallDirection>,
        paste: Option<String>,
    }

    impl ComposerKeymapHandlers for Handlers {
        fn arbitrate(&mut self, _key: ArbitrateKey, _composing: bool) -> ArbitrateOutcome {
            self.outcome
        }
        fn space(&mut self) -> bool {
            false
        }
        fn dismiss_popup(&mut self) {}
        fn recall_history(&mut self, direction: RecallDirection) -> bool {
            self.recalled.push(direction);
            true
        }
        fn can_submit(&mut self) -> bool {
            true
        }
        fn submit(&mut self, accelerated: bool) {
            self.submitted = Some(accelerated);
        }
        fn intake_files(
            &mut self,
            _files: &[PastedFile],
            _directories: Option<&std::collections::BTreeSet<String>>,
        ) {
        }
        fn paste_text(&mut self, text: &str) {
            self.paste = Some(text.into());
        }
    }

    #[test]
    fn ime_enter_neither_submits_nor_breaks_lines() {
        let mut keymap = ComposerKeymap::new();
        let mut handlers = Handlers {
            outcome: ArbitrateOutcome::Pass,
            submitted: None,
            recalled: vec![],
            paste: None,
        };
        let event = ComposerKeyboardEvent {
            key: "Enter".into(),
            is_composing: true,
            ..Default::default()
        };
        assert_eq!(
            keymap.handle_enter(&event, 0, &mut handlers),
            KeymapDisposition::Consumed {
                prevent_default: false
            }
        );
        assert_eq!(handlers.submitted, None);
    }

    #[test]
    fn held_enter_does_not_machine_gun_sends() {
        let mut keymap = ComposerKeymap::new();
        let mut handlers = Handlers {
            outcome: ArbitrateOutcome::Pass,
            submitted: None,
            recalled: vec![],
            paste: None,
        };
        let event = ComposerKeyboardEvent {
            key: "Enter".into(),
            repeat: true,
            ..Default::default()
        };
        assert_eq!(
            keymap.handle_enter(&event, 0, &mut handlers),
            KeymapDisposition::Consumed {
                prevent_default: true
            }
        );
        assert_eq!(handlers.submitted, None);
    }
}
