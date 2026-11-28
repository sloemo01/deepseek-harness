//! Platform-neutral behavior state for the unit's controls.

use std::collections::HashSet;
use std::rc::Rc;

/// Official wordmark geometry: a 24px-high 182px artwork, or the 156px part
/// starting at x=26 when the whale mark is omitted.
pub fn brand_wordmark_size(size: f32, include_mark: bool) -> (f32, f32) {
    let width = if include_mark { 182.0 } else { 156.0 };
    (size * width / 24.0, size)
}

pub const BRAND_WORDMARK_VIEWBOX_WITH_MARK: &str = "0 0 182 24";
pub const BRAND_WORDMARK_VIEWBOX_TEXT_ONLY: &str = "26 0 156 24";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionIndicatorState {
    Disconnected,
    Connecting,
    Recovered,
}

/// Exit-transition length, kept equal to the stylesheet's 150ms fade.
pub const CONNECTION_EXIT_MS: u64 = 150;

/// Retained visual state for the connection indicator's exit transition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectionIndicatorModel {
    rendered: Option<ConnectionIndicatorState>,
    exit_started_ms: Option<u64>,
}

impl ConnectionIndicatorModel {
    /// Apply the externally visible state at `now`. Returns the millisecond at
    /// which a retained exit must be revisited.
    pub fn update(&mut self, state: Option<ConnectionIndicatorState>, now_ms: u64) -> Option<u64> {
        if let Some(state) = state {
            self.rendered = Some(state);
            self.exit_started_ms = None;
            return None;
        }
        if self.rendered.is_some() && self.exit_started_ms.is_none() {
            self.exit_started_ms = Some(now_ms);
            return Some(now_ms + CONNECTION_EXIT_MS);
        }
        if self
            .exit_started_ms
            .is_some_and(|start| now_ms.saturating_sub(start) >= CONNECTION_EXIT_MS)
        {
            self.rendered = None;
            self.exit_started_ms = None;
        }
        None
    }

    pub fn rendered(&self) -> Option<ConnectionIndicatorState> {
        self.rendered
    }

    pub fn leaving(&self, state: Option<ConnectionIndicatorState>) -> bool {
        state.is_none() && self.rendered.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HoverPointer {
    #[default]
    Outside,
    List,
    Card,
}

struct ActiveHoverCard {
    owner: u64,
    dismiss: Rc<dyn Fn()>,
}

/// First-display dwell coordination shared by hover cards in one list.
/// DOM containment is supplied by the native adapter; this type owns the exact
/// warm/pointer/replacement state machine.
#[derive(Default)]
pub struct HoverCardGroupState {
    pointer: HoverPointer,
    warm: bool,
    active: Option<ActiveHoverCard>,
}

impl HoverCardGroupState {
    pub fn is_warm(&self) -> bool {
        self.warm
    }

    pub fn enter(&mut self, over_card: bool) {
        self.pointer = if over_card {
            HoverPointer::Card
        } else {
            HoverPointer::List
        };
        if over_card {
            self.warm = true;
        }
    }

    pub fn leave(&mut self) {
        self.pointer = HoverPointer::Outside;
        if self.active.is_none() {
            self.warm = false;
        }
    }

    pub fn active_owner(&self) -> Option<u64> {
        self.active.as_ref().map(|active| active.owner)
    }

    /// Register the visible card. Replacing a different owner dismisses the
    /// previous card immediately, including keyboard replacement under a pointer.
    pub fn shown(&mut self, owner: u64, dismiss: Rc<dyn Fn()>) {
        if self.pointer == HoverPointer::Card {
            self.pointer = HoverPointer::Outside;
            self.warm = false;
        }
        if self.pointer == HoverPointer::List {
            self.warm = true;
        }
        let previous = self.active.replace(ActiveHoverCard { owner, dismiss });
        if let Some(previous) = previous
            && previous.owner != owner
        {
            (previous.dismiss)();
        }
    }

    pub fn release(&mut self, owner: u64) {
        if self.active_owner() != Some(owner) {
            return;
        }
        self.active = None;
        if self.pointer != HoverPointer::List {
            self.pointer = HoverPointer::Outside;
            self.warm = false;
        }
    }

    /// Pointer-out classification from the DOM adapter: leaving only counts when
    /// the pointer came from group/card and did not enter group/card.
    pub fn pointer_left_group(from_group: bool, into_group: bool) -> bool {
        from_group && !into_group
    }
}

/// Command text receives a keyboard scrollport role only when it overflows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandTextOverflow {
    pub overflows: bool,
}

impl CommandTextOverflow {
    pub fn measure(scroll_width: f32, client_width: f32) -> Self {
        Self {
            overflows: scroll_width > client_width,
        }
    }

    pub fn keyboard_accessible(self) -> bool {
        self.overflows
    }
}

/// Textarea rows in `ConfigField`: at least one, at most eight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigControlKind {
    Choice,
    Secret,
    Text,
}

/// ConfigField's control branching: a finite choice list uses a select with an
/// empty inherited choice; otherwise secrets use password masking and ordinary
/// values use the auto-sized multiline text control.
pub fn config_control_kind(secret: bool, choice_count: usize) -> ConfigControlKind {
    if choice_count > 0 {
        ConfigControlKind::Choice
    } else if secret {
        ConfigControlKind::Secret
    } else {
        ConfigControlKind::Text
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigChoiceAction {
    Reset,
    Change(String),
}

/// Select semantics: the empty inherited option removes the override; every
/// concrete choice stages that value.
pub fn config_choice_action(value: &str) -> ConfigChoiceAction {
    if value.is_empty() {
        ConfigChoiceAction::Reset
    } else {
        ConfigChoiceAction::Change(value.to_owned())
    }
}

pub fn config_textarea_rows(value: &str) -> usize {
    value.split('\n').count().clamp(1, 8)
}

/// Inline-editor key arbitration. Enter saves, Shift+Enter inserts a line,
/// composition Enter belongs to the IME, and Escape cancels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineEditorKeyAction {
    Pass,
    Save,
    Newline,
    Cancel,
}

pub fn inline_editor_key_action(
    key: &str,
    shift: bool,
    composing: bool,
    legacy_ime_key_code: bool,
) -> InlineEditorKeyAction {
    if key == "escape" {
        return InlineEditorKeyAction::Cancel;
    }
    if key != "enter" || shift || composing || legacy_ime_key_code {
        return if key == "enter" && shift {
            InlineEditorKeyAction::Newline
        } else {
            InlineEditorKeyAction::Pass
        };
    }
    InlineEditorKeyAction::Save
}

pub const MARQUEE_MIN_REVEAL_PX: f32 = 8.0;
pub const MARQUEE_PX_PER_MS: f32 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarqueeTravel {
    pub range_px: f32,
    pub duration_ms: u64,
}

/// Measure how far text overflows and the constant-speed travel time. Overflow
/// of at most 8px stays put rather than visibly jittering.
pub fn marquee_travel(scroll_width: f32, client_width: f32) -> Option<MarqueeTravel> {
    let range = scroll_width - client_width;
    (range > MARQUEE_MIN_REVEAL_PX).then(|| MarqueeTravel {
        range_px: range,
        duration_ms: (range / MARQUEE_PX_PER_MS).round() as u64,
    })
}

/// Hover/hold state for one marquee. Touch enter is filtered by the adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoverMarqueeState {
    pub hovered: bool,
    pub held: bool,
}

impl HoverMarqueeState {
    pub fn pointer_enter(&mut self, touch: bool) {
        if !touch {
            self.hovered = true;
        }
    }

    pub fn pointer_leave(&mut self) {
        self.hovered = false;
    }

    pub fn active(self) -> bool {
        self.hovered || self.held
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Separator { id: String },
    Label { id: String, text: String },
    Item { id: String, has_icon: bool },
}

impl MenuEntry {
    fn id(&self) -> &str {
        match self {
            Self::Separator { id } | Self::Label { id, .. } | Self::Item { id, .. } => id,
        }
    }
}

/// Mark rows that reserve a leading icon column within each separator-delimited
/// group. Only contextual menus align their icons this way.
pub fn menu_icon_columns(entries: &[MenuEntry], contextual: bool) -> HashSet<String> {
    let mut aligned = HashSet::new();
    if !contextual {
        return aligned;
    }
    let mut group: Vec<&MenuEntry> = Vec::new();
    let mut finish = |group: &mut Vec<&MenuEntry>| {
        if group
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item { has_icon: true, .. }))
        {
            for entry in group.drain(..) {
                aligned.insert(entry.id().to_owned());
            }
        } else {
            group.clear();
        }
    };
    for entry in entries {
        if matches!(entry, MenuEntry::Separator { .. }) {
            finish(&mut group);
        } else {
            group.push(entry);
        }
    }
    finish(&mut group);
    aligned
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickyMenuGroupObservation {
    pub at_top: bool,
    pub above: bool,
}

impl StickyMenuGroupObservation {
    pub fn stuck(self) -> bool {
        self.at_top && self.above
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StickyMenuGroupState {
    pub observation: StickyMenuGroupObservation,
    top_time: f64,
    above_time: f64,
}

impl StickyMenuGroupState {
    pub fn observe_start(&mut self, above: bool, time: f64) {
        if time >= self.above_time {
            self.observation.above = above;
            self.above_time = time;
        }
    }

    pub fn observe_section(
        &mut self,
        intersecting: bool,
        bottom_above_top: bool,
        top_above: bool,
        time: f64,
    ) {
        if time >= self.top_time {
            self.observation.at_top = intersecting && bottom_above_top;
            self.top_time = time;
        }
        if time >= self.above_time {
            self.observation.above = top_above;
            self.above_time = time;
        }
    }

    pub fn clear(&mut self) {
        self.observation = StickyMenuGroupObservation::default();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKeyAction {
    Pass,
    Close,
    WrapFocus(usize),
}

/// Foreground-modal keyboard ownership. Escape closes only unmodified,
/// non-repeated presses. Tab wraps at the first/last focusable index; when the
/// dialog itself or an outside element is active the integration focuses the
/// first/last control rather than letting focus escape.
pub fn modal_tab_wrap(focused: Option<usize>, count: usize, shift: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match (shift, focused) {
        (true, Some(0) | None) => Some(count - 1),
        (false, Some(index)) if index + 1 == count => Some(0),
        (false, None) => Some(0),
        _ => None,
    }
}

pub fn modal_escape_closes(
    key: &str,
    shift: bool,
    ctrl: bool,
    alt: bool,
    platform: bool,
    repeat: bool,
) -> bool {
    key == "escape" && !shift && !ctrl && !alt && !platform && !repeat
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceIconKind {
    Session,
    File,
    Folder,
}

/// Generated glyph used by the native adapter. Session artwork in the oracle is
/// a shared custom glyph; `new-chat-outline` is the closest generated product glyph.
pub fn reference_icon_glyph(kind: ReferenceIconKind) -> &'static str {
    match kind {
        ReferenceIconKind::Session => "new-chat-outline",
        ReferenceIconKind::File => "browse-outline",
        ReferenceIconKind::Folder => "folder-close",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTypeKind {
    Code,
    Excel,
    Folder,
    Html,
    Image,
    Markdown,
    Other,
    Pdf,
    Ppt,
    Video,
    Word,
}

/// `FileTypeIcon.module.css` token-role classification. Actual palette values
/// remain theme-owned, while violet is the fixed supplied-artwork color.
pub fn file_type_color_role(kind: FileTypeKind) -> &'static str {
    match kind {
        FileTypeKind::Code | FileTypeKind::Html | FileTypeKind::Markdown => "deepseek-500",
        FileTypeKind::Excel => "green-500",
        FileTypeKind::Folder => "amber-400",
        FileTypeKind::Image | FileTypeKind::Video => "violet-139-118-246",
        FileTypeKind::Other => "neutral-bluish-300",
        FileTypeKind::Pdf => "red-600",
        FileTypeKind::Ppt => "amber-500",
        FileTypeKind::Word => "deepseek-450",
    }
}

/// Resolve a language hint to the shared highlighter's grammar id. The table
/// intentionally rejects object-like/prototype names by using an explicit match.
pub fn grammar_for_hint(lang: Option<&str>) -> Option<&'static str> {
    let lang = lang?.to_ascii_lowercase();
    Some(match lang.as_str() {
        "typescript" | "ts" | "tsx" | "javascript" | "js" | "jsx" => "typescript",
        "shellscript" | "bash" | "sh" | "shell" | "zsh" => "shellscript",
        "json" | "jsonc" => "json",
        "py" | "python" => "python",
        "rb" | "ruby" => "ruby",
        "go" => "go",
        "rs" | "rust" => "rust",
        "java" => "java",
        "c" => "c",
        "cpp" => "cpp",
        "cs" | "csharp" => "csharp",
        "kotlin" => "kotlin",
        "swift" => "swift",
        "php" => "php",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "ini" | "properties" => "ini",
        "md" | "markdown" => "markdown",
        "mdx" => "mdx",
        "html" => "html",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "sql" => "sql",
        "xml" => "xml",
        "lua" => "lua",
        "bat" | "batch" => "bat",
        "powershell" | "ps1" | "ps" => "powershell",
        "fish" => "fish",
        "dotenv" | "env" => "dotenv",
        "log" => "log",
        "csv" => "csv",
        "diff" | "patch" => "diff",
        "http" => "http",
        "rst" => "rst",
        "latex" | "tex" => "latex",
        "bibtex" | "bib" => "bibtex",
        "asciidoc" | "adoc" => "asciidoc",
        "r" => "r",
        "julia" | "jl" => "julia",
        "dart" => "dart",
        "scala" => "scala",
        "clojure" | "clj" => "clojure",
        "erlang" | "erl" => "erlang",
        "elixir" | "ex" | "exs" => "elixir",
        "haskell" | "hs" => "haskell",
        "fsharp" | "fs" | "fsi" | "fsx" => "fsharp",
        "vb" | "vbnet" => "vb",
        "perl" | "pl" | "pm" => "perl",
        "verilog" | "v" => "verilog",
        "system-verilog" | "systemverilog" | "sv" | "svh" => "system-verilog",
        "graphql" | "gql" => "graphql",
        "proto" | "protobuf" => "proto",
        "hcl" | "tf" | "tfvars" => "hcl",
        "nix" => "nix",
        "vue" => "vue",
        "svelte" => "svelte",
        "make" | "makefile" | "mk" => "make",
        "cmake" => "cmake",
        "groovy" | "gradle" => "groovy",
        _ => return None,
    })
}

pub fn supports_highlighting(lang: Option<&str>) -> bool {
    grammar_for_hint(lang).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn wordmark_geometry_matches_the_artwork() {
        assert_eq!(brand_wordmark_size(24.0, true), (182.0, 24.0));
        assert_eq!(brand_wordmark_size(12.0, false), (78.0, 12.0));
    }

    #[test]
    fn connection_exit_retains_the_last_state_for_150ms() {
        let mut model = ConnectionIndicatorModel::default();
        assert_eq!(
            model.update(Some(ConnectionIndicatorState::Disconnected), 0),
            None
        );
        assert_eq!(model.update(None, 10), Some(160));
        assert_eq!(
            model.rendered(),
            Some(ConnectionIndicatorState::Disconnected)
        );
        model.update(None, 159);
        assert!(model.rendered().is_some());
        model.update(None, 160);
        assert_eq!(model.rendered(), None);
    }

    #[test]
    fn hover_group_replaces_cards_and_ends_warmth_on_release() {
        let dismissed = Rc::new(RefCell::new(0));
        let mut group = HoverCardGroupState::default();
        group.enter(false);
        let first_dismissed = dismissed.clone();
        group.shown(1, Rc::new(move || *first_dismissed.borrow_mut() += 1));
        assert!(group.is_warm());
        group.shown(2, Rc::new(|| {}));
        assert_eq!(*dismissed.borrow(), 1);
        group.leave();
        assert!(group.is_warm());
        group.release(2);
        assert!(!group.is_warm());
        group.release(1);
        assert_eq!(*dismissed.borrow(), 1);
    }

    #[test]
    fn marquee_and_config_measurements_match_css_rules() {
        assert_eq!(marquee_travel(108.0, 100.0), None);
        assert_eq!(
            marquee_travel(109.0, 100.0),
            Some(MarqueeTravel {
                range_px: 9.0,
                duration_ms: 300
            })
        );
        assert_eq!(config_textarea_rows(""), 1);
        assert_eq!(config_textarea_rows("a\nb"), 2);
        assert_eq!(config_textarea_rows("1\n2\n3\n4\n5\n6\n7\n8\n9"), 8);
    }

    #[test]
    fn inline_editor_enter_arbitration_preserves_ime_and_shift() {
        assert_eq!(
            inline_editor_key_action("escape", false, false, false),
            InlineEditorKeyAction::Cancel
        );
        assert_eq!(
            inline_editor_key_action("enter", false, false, false),
            InlineEditorKeyAction::Save
        );
        assert_eq!(
            inline_editor_key_action("enter", true, false, false),
            InlineEditorKeyAction::Newline
        );
        assert_eq!(
            inline_editor_key_action("enter", false, true, false),
            InlineEditorKeyAction::Pass
        );
        assert_eq!(
            inline_editor_key_action("enter", false, false, true),
            InlineEditorKeyAction::Pass
        );
    }

    #[test]
    fn contextual_icon_columns_reset_at_separators() {
        let entries = vec![
            MenuEntry::Item {
                id: "a".into(),
                has_icon: false,
            },
            MenuEntry::Item {
                id: "b".into(),
                has_icon: true,
            },
            MenuEntry::Separator { id: "s".into() },
            MenuEntry::Item {
                id: "c".into(),
                has_icon: false,
            },
        ];
        let aligned = menu_icon_columns(&entries, true);
        assert!(aligned.contains("a"));
        assert!(aligned.contains("b"));
        assert!(!aligned.contains("c"));
        assert!(menu_icon_columns(&entries, false).is_empty());
        assert_eq!(grammar_for_hint(Some("TSX")), Some("typescript"));
        assert_eq!(grammar_for_hint(Some("tfvars")), Some("hcl"));
        assert_eq!(grammar_for_hint(Some("__proto__")), None);
    }

    #[test]
    fn config_control_branching_and_choice_reset_match_the_oracle() {
        assert_eq!(config_control_kind(false, 0), ConfigControlKind::Text);
        assert_eq!(config_control_kind(true, 0), ConfigControlKind::Secret);
        assert_eq!(config_control_kind(true, 2), ConfigControlKind::Choice);
        assert_eq!(config_choice_action(""), ConfigChoiceAction::Reset);
        assert_eq!(
            config_choice_action("a"),
            ConfigChoiceAction::Change("a".to_owned())
        );
    }

    #[test]
    fn modal_keyboard_arbitration_wraps_only_at_edges_and_rejects_modified_escape() {
        assert_eq!(modal_tab_wrap(None, 2, false), Some(0));
        assert_eq!(modal_tab_wrap(None, 2, true), Some(1));
        assert_eq!(modal_tab_wrap(Some(1), 2, false), Some(0));
        assert_eq!(modal_tab_wrap(Some(0), 2, true), Some(1));
        assert_eq!(modal_tab_wrap(Some(0), 2, false), None);
        assert!(modal_escape_closes(
            "escape", false, false, false, false, false
        ));
        assert!(!modal_escape_closes(
            "escape", false, false, false, false, true
        ));
        assert!(!modal_escape_closes(
            "escape", true, false, false, false, false
        ));
    }
}
