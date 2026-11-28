//! Terminal ANSI sanitization, cursor replay, SGR folding, and styled-run parsing.
//!
//! This is the native counterpart of `packages/client/ui-primitives/src/ansi.ts`.
//! The implementation intentionally mirrors anser's chunk state machine because
//! the TypeScript surface exposes anser-resolved RGB triples and decorations.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Inline style carried by one terminal text run. String color values keep the
/// exact CSS/token representation the TypeScript component exposes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnsiStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_decoration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
}

impl AnsiStyle {
    fn is_empty(&self) -> bool {
        self.color.is_none()
            && self.background_color.is_none()
            && self.font_weight.is_none()
            && self.opacity.is_none()
            && self.font_style.is_none()
            && self.text_decoration.is_none()
            && self.visibility.is_none()
    }
}

/// One run of terminal text; `style` is `None` for text that carries no SGR state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnsiSpan {
    pub text: String,
    pub style: Option<AnsiStyle>,
}

/// The spans of one output line, in order.
pub type AnsiLine = Vec<AnsiSpan>;

const TOKEN_BY_BASIC_RGB: &[(&str, &str)] = &[
    ("0,0,0", "var(--dsw-alias-label-primary)"),
    ("255,255,255", "var(--dsw-alias-label-primary)"),
    ("85,85,85", "var(--dsw-alias-label-tertiary)"),
    ("187,0,0", "var(--dsw-alias-state-error-primary)"),
    ("255,85,85", "var(--dsw-alias-state-error-secondary)"),
    ("0,187,0", "var(--dsw-alias-state-success-primary)"),
    ("0,255,0", "var(--dsw-alias-state-success-secondary)"),
    ("187,187,0", "var(--dsw-alias-state-warn-primary)"),
    ("255,255,85", "var(--dsw-alias-state-warn-secondary)"),
    ("0,0,187", "var(--dsw-alias-state-business-primary)"),
    ("85,85,255", "var(--dsw-static-blue-400)"),
    ("0,187,187", "var(--dsw-static-blue-600)"),
    ("85,255,255", "var(--dsw-static-blue-500)"),
];

const ANSI_NORMAL: &[&str] = &[
    "0, 0, 0",
    "187, 0, 0",
    "0, 187, 0",
    "187, 187, 0",
    "0, 0, 187",
    "187, 0, 187",
    "0, 187, 187",
    "255,255,255",
];
const ANSI_BRIGHT: &[&str] = &[
    "85, 85, 85",
    "255, 85, 85",
    "0, 255, 0",
    "255, 255, 85",
    "85, 85, 255",
    "255, 85, 255",
    "85, 255, 255",
    "255, 255, 255",
];

fn palette_color(index: u8) -> Option<String> {
    let index = index as usize;
    if index < 8 {
        return Some(ANSI_NORMAL[index].to_string());
    }
    if index < 16 {
        return Some(ANSI_BRIGHT[index - 8].to_string());
    }
    if index < 232 {
        const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let value = index - 16;
        let r = value / 36;
        let g = (value % 36) / 6;
        let b = value % 6;
        return Some(format!("{}, {}, {}", LEVELS[r], LEVELS[g], LEVELS[b]));
    }
    if index < 256 {
        let level = 8 + (index - 232) * 10;
        return Some(format!("{level}, {level}, {level}"));
    }
    None
}

fn in_ranges(code: u32, ranges: &[(u32, u32)]) -> bool {
    ranges
        .iter()
        .any(|(start, end)| (*start..=*end).contains(&code))
}

/// Combining marks and format controls matching the source's
/// `\\p{Mn}\\p{Me}\\p{Cf}\\u200b-\\u200f\\u2060` zero-width class.
fn is_zero_width(char: char) -> bool {
    let code = char as u32;
    code == 0x00ad
        || (0x200b..=0x200f).contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2060..=0x2064).contains(&code)
        || in_ranges(
            code,
            &[
                (0x0300, 0x036f),
                (0x0483, 0x0489),
                (0x0591, 0x05bd),
                (0x05bf, 0x05bf),
                (0x05c1, 0x05c2),
                (0x05c4, 0x05c5),
                (0x0610, 0x061a),
                (0x061c, 0x061c),
                (0x064b, 0x065f),
                (0x0670, 0x0670),
                (0x06d6, 0x06dc),
                (0x06df, 0x06e4),
                (0x06e7, 0x06e8),
                (0x06ea, 0x06ed),
                (0x0711, 0x0711),
                (0x0730, 0x074a),
                (0x07a6, 0x07b0),
                (0x07eb, 0x07f3),
                (0x0816, 0x0819),
                (0x081b, 0x0823),
                (0x0825, 0x0827),
                (0x0829, 0x082d),
                (0x0859, 0x085b),
                (0x08e3, 0x0902),
                (0x093a, 0x093a),
                (0x093c, 0x093c),
                (0x0941, 0x0948),
                (0x094d, 0x094d),
                (0x0951, 0x0957),
                (0x0962, 0x0963),
                (0x0981, 0x0981),
                (0x09bc, 0x09bc),
                (0x09c1, 0x09c4),
                (0x09cd, 0x09cd),
                (0x09e2, 0x09e3),
                (0x0a01, 0x0a02),
                (0x0a3c, 0x0a3c),
                (0x0a41, 0x0a42),
                (0x0a47, 0x0a48),
                (0x0a4b, 0x0a4d),
                (0x0a51, 0x0a51),
                (0x0a70, 0x0a71),
                (0x0a75, 0x0a75),
                (0x0a81, 0x0a82),
                (0x0abc, 0x0abc),
                (0x0ac1, 0x0ac5),
                (0x0ac7, 0x0ac8),
                (0x0acd, 0x0acd),
                (0x0ae2, 0x0ae3),
                (0x0b01, 0x0b01),
                (0x0b3c, 0x0b3c),
                (0x0b3f, 0x0b3f),
                (0x0b41, 0x0b44),
                (0x0b4d, 0x0b4d),
                (0x0b56, 0x0b56),
                (0x0b62, 0x0b63),
                (0x0c00, 0x0c00),
                (0x0c04, 0x0c04),
                (0x0c3e, 0x0c40),
                (0x0c46, 0x0c48),
                (0x0c4a, 0x0c4d),
                (0x0c55, 0x0c56),
                (0x0c62, 0x0c63),
                (0x0c81, 0x0c81),
                (0x0cbc, 0x0cbc),
                (0x0cbf, 0x0cbf),
                (0x0cc6, 0x0cc6),
                (0x0ccc, 0x0ccd),
                (0x0ce2, 0x0ce3),
                (0x0d01, 0x0d01),
                (0x0d41, 0x0d44),
                (0x0d4d, 0x0d4d),
                (0x0d62, 0x0d63),
                (0x0dca, 0x0dca),
                (0x0dd2, 0x0dd4),
                (0x0dd6, 0x0dd6),
                (0x0e31, 0x0e31),
                (0x0e34, 0x0e3a),
                (0x0e47, 0x0e4e),
                (0x0eb1, 0x0eb1),
                (0x0eb4, 0x0eb9),
                (0x0ebb, 0x0ebc),
                (0x0ec8, 0x0ecd),
                (0x0f18, 0x0f19),
                (0x0f35, 0x0f35),
                (0x0f37, 0x0f37),
                (0x0f39, 0x0f39),
                (0x0f71, 0x0f7e),
                (0x0f80, 0x0f84),
                (0x0f86, 0x0f87),
                (0x0f8d, 0x0f97),
                (0x0f99, 0x0fbc),
                (0x102d, 0x1030),
                (0x1032, 0x1037),
                (0x1039, 0x103a),
                (0x103d, 0x103e),
                (0x1058, 0x1059),
                (0x105e, 0x1060),
                (0x1071, 0x1074),
                (0x1082, 0x1082),
                (0x1085, 0x1086),
                (0x108d, 0x108d),
                (0x109d, 0x109d),
                (0x135d, 0x135f),
                (0x1712, 0x1714),
                (0x1732, 0x1734),
                (0x1752, 0x1753),
                (0x1772, 0x1773),
                (0x17b4, 0x17b5),
                (0x17b7, 0x17bd),
                (0x17c6, 0x17c6),
                (0x17c9, 0x17d3),
                (0x180b, 0x180e),
                (0x18a9, 0x18a9),
                (0x1920, 0x1922),
                (0x1927, 0x1928),
                (0x1932, 0x1932),
                (0x1939, 0x193b),
                (0x1a17, 0x1a18),
                (0x1a1b, 0x1a1b),
                (0x1a56, 0x1a56),
                (0x1a58, 0x1a5e),
                (0x1a60, 0x1a60),
                (0x1a62, 0x1a62),
                (0x1a65, 0x1a6c),
                (0x1a73, 0x1a7c),
                (0x1a7f, 0x1a7f),
                (0x1ab0, 0x1aff),
                (0x1b00, 0x1b03),
                (0x1b34, 0x1b34),
                (0x1b36, 0x1b3a),
                (0x1b3c, 0x1b3c),
                (0x1b42, 0x1b42),
                (0x1b6b, 0x1b73),
                (0x1b80, 0x1b81),
                (0x1ba2, 0x1ba5),
                (0x1ba8, 0x1ba9),
                (0x1bab, 0x1bad),
                (0x1be6, 0x1be6),
                (0x1be8, 0x1be9),
                (0x1bed, 0x1bed),
                (0x1bef, 0x1bf1),
                (0x1c2c, 0x1c33),
                (0x1c36, 0x1c37),
                (0x1cd0, 0x1cd2),
                (0x1cd4, 0x1ce0),
                (0x1ce2, 0x1ce8),
                (0x1ced, 0x1ced),
                (0x1cf4, 0x1cf4),
                (0x1cf8, 0x1cf9),
                (0x1dc0, 0x1dff),
                (0x20d0, 0x20f0),
                (0x2cef, 0x2cf1),
                (0x2d7f, 0x2d7f),
                (0x2de0, 0x2dff),
                (0x302a, 0x302d),
                (0x3099, 0x309a),
                (0xa66f, 0xa672),
                (0xa674, 0xa67d),
                (0xa69e, 0xa69f),
                (0xa6f0, 0xa6f1),
                (0xa802, 0xa802),
                (0xa806, 0xa806),
                (0xa80b, 0xa80b),
                (0xa825, 0xa826),
                (0xa8c4, 0xa8c4),
                (0xa8e0, 0xa8f1),
                (0xa926, 0xa92d),
                (0xa947, 0xa951),
                (0xa980, 0xa982),
                (0xa9b3, 0xa9b3),
                (0xa9b6, 0xa9b9),
                (0xa9bc, 0xa9bc),
                (0xa9e5, 0xa9e5),
                (0xaa29, 0xaa2e),
                (0xaa31, 0xaa32),
                (0xaa35, 0xaa36),
                (0xaa43, 0xaa43),
                (0xaa4c, 0xaa4c),
                (0xaa7c, 0xaa7c),
                (0xaab0, 0xaab0),
                (0xaab2, 0xaab4),
                (0xaab7, 0xaab8),
                (0xaabe, 0xaabf),
                (0xaac1, 0xaac1),
                (0xaaec, 0xaaed),
                (0xaaf6, 0xaaf6),
                (0xabe5, 0xabe5),
                (0xabe8, 0xabe8),
                (0xabed, 0xabed),
                (0xfb1e, 0xfb1e),
                (0xfe00, 0xfe0f),
                (0xfe20, 0xfe2f),
                (0xfeff, 0xfeff),
                (0xfff9, 0xfffb),
                (0x101fd, 0x101fd),
                (0x102e0, 0x102e0),
                (0x10376, 0x1037a),
                (0x10a01, 0x10a03),
                (0x10a05, 0x10a06),
                (0x10a0c, 0x10a0f),
                (0x10a38, 0x10a3a),
                (0x10a3f, 0x10a3f),
                (0x10ae5, 0x10ae6),
                (0x11001, 0x11001),
                (0x11038, 0x11046),
                (0x1107f, 0x11081),
                (0x110b3, 0x110b6),
                (0x110b9, 0x110ba),
                (0x11100, 0x11102),
                (0x11127, 0x1112b),
                (0x1112d, 0x11134),
                (0x11173, 0x11173),
                (0x11180, 0x11181),
                (0x111b6, 0x111be),
                (0x111ca, 0x111cc),
                (0x1122f, 0x11231),
                (0x11234, 0x11234),
                (0x11236, 0x11237),
                (0x112df, 0x112df),
                (0x112e3, 0x112ea),
                (0x11300, 0x11301),
                (0x1133c, 0x1133c),
                (0x11340, 0x11340),
                (0x11366, 0x1136c),
                (0x11370, 0x11374),
                (0x11438, 0x1143f),
                (0x11442, 0x11444),
                (0x11446, 0x11446),
                (0x114b3, 0x114b8),
                (0x114ba, 0x114ba),
                (0x114bf, 0x114c0),
                (0x114c2, 0x114c3),
                (0x115b2, 0x115b5),
                (0x115bc, 0x115bd),
                (0x115bf, 0x115c0),
                (0x115dc, 0x115dd),
                (0x11633, 0x1163a),
                (0x1163d, 0x1163d),
                (0x1163f, 0x11640),
                (0x116ab, 0x116ab),
                (0x116ad, 0x116ad),
                (0x116b0, 0x116b5),
                (0x116b7, 0x116b7),
                (0x1171d, 0x1171f),
                (0x11722, 0x11725),
                (0x11727, 0x1172b),
                (0x11c30, 0x11c36),
                (0x11c38, 0x11c3d),
                (0x11c3f, 0x11c3f),
                (0x11c92, 0x11ca7),
                (0x11caa, 0x11cb0),
                (0x11cb2, 0x11cb3),
                (0x11cb5, 0x11cb6),
                (0x11d31, 0x11d36),
                (0x11d3a, 0x11d3a),
                (0x11d3c, 0x11d3d),
                (0x11d3f, 0x11d45),
                (0x11d47, 0x11d47),
                (0x16af0, 0x16af4),
                (0x16b30, 0x16b36),
                (0x16f8f, 0x16f92),
                (0x1bc9d, 0x1bc9e),
                (0x1bca0, 0x1bca3),
                (0x1d167, 0x1d169),
                (0x1d173, 0x1d182),
                (0x1d185, 0x1d18b),
                (0x1d1aa, 0x1d1ad),
                (0x1d242, 0x1d244),
                (0x1da00, 0x1da36),
                (0x1da3b, 0x1da6c),
                (0x1da75, 0x1da75),
                (0x1da84, 0x1da84),
                (0x1da9b, 0x1da9f),
                (0x1daa1, 0x1daaf),
                (0x1e000, 0x1e006),
                (0x1e008, 0x1e018),
                (0x1e01b, 0x1e021),
                (0x1e023, 0x1e024),
                (0x1e026, 0x1e02a),
                (0x1e8d0, 0x1e8d6),
                (0x1e944, 0x1e94a),
                (0xe0001, 0xe0001),
                (0xe0020, 0xe007f),
                (0xe0100, 0xe01ef),
            ],
        )
}

/// Characters a terminal advances two columns for: Han, Hiragana, Katakana,
/// Hangul, fullwidth forms, CJK punctuation, and emoji-presentation characters.
/// Text-presentation symbols such as `✓` intentionally stay outside the emoji
/// ranges, matching the TypeScript regex.
fn is_wide(text: &str) -> bool {
    let Some(char) = text.chars().next() else {
        return false;
    };
    let code = char as u32;
    if code < 0x1100 {
        return false;
    }
    (0xff01..=0xff60).contains(&code)
        || (0x3000..=0x303e).contains(&code)
        || in_ranges(
            code,
            &[
                (0x1100, 0x11ff),
                (0x2e80, 0x2eff),
                (0x3040, 0x30ff),
                (0x3130, 0x318f),
                (0x31f0, 0x31ff),
                (0x3400, 0x4dbf),
                (0x4e00, 0x9fff),
                (0xa960, 0xa97f),
                (0xac00, 0xd7af),
                (0xd7b0, 0xd7ff),
                (0xf900, 0xfaff),
                (0x1f000, 0x1faff),
                (0x20000, 0x2a6df),
                (0x2a700, 0x2ebef),
                (0x2f800, 0x2fa1f),
                (0x30000, 0x323af),
            ],
        )
        || matches!(code, 0x2639 | 0x263a)
}

/// Normalized graphic state used while replaying a terminal column buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SgrState {
    pub fg: String,
    pub bg: String,
    pub attrs: Vec<String>,
}

impl SgrState {
    fn none() -> Self {
        Self::default()
    }
}

fn attr_closers(code: &str) -> Option<&'static [&'static str]> {
    match code {
        "22" => Some(&["1", "2"]),
        "23" => Some(&["3"]),
        "24" => Some(&["4"]),
        "25" => Some(&["5", "6"]),
        "27" => Some(&["7"]),
        "28" => Some(&["8"]),
        "29" => Some(&["9"]),
        _ => None,
    }
}

/// Fold one SGR sequence's raw parameters into normalized terminal state.
pub fn fold_sgr(state: &SgrState, params: &str) -> SgrState {
    let codes: Vec<&str> = if params.is_empty() {
        vec!["0"]
    } else {
        params.split(';').collect()
    };
    let mut next = state.clone();
    let mut index = 0;
    while index < codes.len() {
        let code = codes[index];
        if code.is_empty() || code == "0" {
            next = SgrState::none();
            index += 1;
            continue;
        }
        if code == "38" || code == "48" {
            let kind = codes.get(index + 1).copied().unwrap_or("");
            let span = if kind == "2" {
                4
            } else if kind == "5" {
                2
            } else {
                0
            };
            let end = (index + span + 1).min(codes.len());
            let value = codes[index..end].join(";");
            if code == "38" {
                next.fg = value;
            } else {
                next.bg = value;
            }
            index += span + 1;
            continue;
        }
        if let Some(closes) = attr_closers(code) {
            next.attrs.retain(|attr| !closes.contains(&attr.as_str()));
            index += 1;
            continue;
        }
        let numeric = code.parse::<u32>().unwrap_or(u32::MAX);
        if code == "39" {
            next.fg.clear();
        } else if code == "49" {
            next.bg.clear();
        } else if (30..=37).contains(&numeric) || (90..=97).contains(&numeric) {
            next.fg = code.to_string();
        } else if (40..=47).contains(&numeric) || (100..=107).contains(&numeric) {
            next.bg = code.to_string();
        } else if !next.attrs.iter().any(|attr| attr == code) {
            next.attrs.push(code.to_string());
        }
        index += 1;
    }
    next
}

/// Render a normalized state as the one canonical sequence establishing it.
pub fn open_sgr(state: &SgrState) -> String {
    let mut codes = state.attrs.clone();
    if !state.fg.is_empty() {
        codes.push(state.fg.clone());
    }
    if !state.bg.is_empty() {
        codes.push(state.bg.clone());
    }
    if codes.is_empty() {
        String::new()
    } else {
        format!("\u{1b}[{}m", codes.join(";"))
    }
}

/// Whether two normalized states are identical.
pub fn same_sgr(a: &SgrState, b: &SgrState) -> bool {
    a == b
}

#[derive(Clone, Debug)]
struct Cell {
    sgr: SgrState,
    char: String,
    spacer: bool,
}

fn cell(sgr: &SgrState, char: impl Into<String>) -> Cell {
    Cell {
        sgr: sgr.clone(),
        char: char.into(),
        spacer: false,
    }
}

#[derive(Clone, Copy, Debug)]
struct CsiMatch<'a> {
    start: usize,
    end: usize,
    params: &'a str,
    final_byte: u8,
}

fn next_csi(text: &str, from: usize) -> Option<CsiMatch<'_>> {
    let bytes = text.as_bytes();
    let mut search = from;
    while search + 1 < bytes.len() {
        let relative = text[search..].find("\u{1b}[")?;
        let start = search + relative;
        let mut index = start + 2;
        while index < bytes.len() && (0x30..=0x3f).contains(&bytes[index]) {
            index += 1;
        }
        let params_end = index;
        while index < bytes.len() && (0x20..=0x2f).contains(&bytes[index]) {
            index += 1;
        }
        if index < bytes.len() && (0x40..=0x7e).contains(&bytes[index]) {
            return Some(CsiMatch {
                start,
                end: index + 1,
                params: &text[start + 2..params_end],
                final_byte: bytes[index],
            });
        }
        search = start + 2;
    }
    None
}

fn needs_replay(line: &str) -> bool {
    if line.contains('\r') || line.contains('\u{8}') {
        return true;
    }
    let mut at = 0;
    while let Some(csi) = next_csi(line, at) {
        if csi.final_byte == b'K' {
            return true;
        }
        at = csi.end;
    }
    false
}

/// Replay one line's cursor movements into a terminal column buffer.
pub fn replay_line(line: &str, entry_sgr: &SgrState) -> (String, SgrState) {
    let mut columns: Vec<Option<Cell>> = Vec::new();
    let mut cursor = 0usize;
    let mut sgr = entry_sgr.clone();

    fn ensure(columns: &mut Vec<Option<Cell>>, index: usize) {
        if columns.len() <= index {
            columns.resize(index + 1, None);
        }
    }

    fn clear(columns: &mut Vec<Option<Cell>>, index: usize, fill: char, sgr: &SgrState) {
        ensure(columns, index);
        let existing = columns[index].clone();
        if existing.as_ref().is_some_and(|cell| cell.spacer) && index > 0 {
            ensure(columns, index - 1);
            columns[index - 1] = Some(cell(sgr, fill.to_string()));
        } else if existing.as_ref().is_some_and(|cell| is_wide(&cell.char))
            && columns
                .get(index + 1)
                .and_then(|entry| entry.as_ref())
                .is_some_and(|next| next.spacer)
        {
            columns[index + 1] = Some(cell(sgr, fill.to_string()));
        }
        columns[index] = Some(cell(sgr, fill.to_string()));
    }

    fn consume(chunk: &str, columns: &mut Vec<Option<Cell>>, cursor: &mut usize, sgr: &SgrState) {
        const TAB_WIDTH: usize = 8;
        for char in chunk.chars() {
            if char == '\r' {
                *cursor = 0;
                continue;
            }
            if char == '\u{8}' {
                *cursor = cursor.saturating_sub(1);
                continue;
            }
            if char == '\t' {
                let stop = *cursor + TAB_WIDTH - (*cursor % TAB_WIDTH);
                while *cursor < stop {
                    ensure(columns, *cursor);
                    if columns[*cursor].is_none() {
                        columns[*cursor] = Some(cell(sgr, " "));
                    }
                    *cursor += 1;
                }
                continue;
            }
            if is_zero_width(char) {
                if *cursor > 0 {
                    if let Some(Some(base)) = columns.get_mut(*cursor - 1) {
                        base.char.push(char);
                    }
                }
                continue;
            }
            clear(columns, *cursor, ' ', sgr);
            columns[*cursor] = Some(cell(sgr, char.to_string()));
            *cursor += 1;
            if is_wide(&char.to_string()) {
                ensure(columns, *cursor);
                columns[*cursor] = Some(Cell {
                    sgr: sgr.clone(),
                    char: String::new(),
                    spacer: true,
                });
                *cursor += 1;
            }
        }
    }

    let mut at = 0usize;
    while let Some(csi) = next_csi(line, at) {
        consume(&line[at..csi.start], &mut columns, &mut cursor, &sgr);
        at = csi.end;
        if csi.final_byte == b'K' {
            let mode = csi.params.split(';').next().unwrap_or("");
            if mode == "1" {
                for index in 0..=cursor {
                    clear(&mut columns, index, ' ', &sgr);
                }
            } else if mode == "2" {
                columns.clear();
            } else {
                columns.truncate(cursor);
            }
            continue;
        }
        if csi.final_byte == b'm' {
            sgr = fold_sgr(&sgr, csi.params);
        }
    }
    consume(&line[at..], &mut columns, &mut cursor, &sgr);

    let mut out = String::new();
    let mut active = entry_sgr.clone();
    for index in 0..columns.len() {
        let column = columns[index].clone().unwrap_or_else(|| Cell {
            sgr: SgrState::none(),
            char: " ".into(),
            spacer: false,
        });
        if !same_sgr(&column.sgr, &active) {
            if !same_sgr(&active, &SgrState::none()) {
                out.push_str("\u{1b}[0m");
            }
            out.push_str(&open_sgr(&column.sgr));
            active = column.sgr.clone();
        }
        let lead_intact = index > 0
            && columns
                .get(index - 1)
                .and_then(|entry| entry.as_ref())
                .is_some_and(|previous| is_wide(&previous.char));
        if column.spacer && !lead_intact {
            out.push(' ');
        } else {
            out.push_str(&column.char);
        }
    }
    if !same_sgr(&active, &sgr) {
        if !same_sgr(&active, &SgrState::none()) {
            out.push_str("\u{1b}[0m");
        }
        out.push_str(&open_sgr(&sgr));
    }
    (out, sgr)
}

/// Replay every line's cursor movements while threading SGR state across lines.
pub fn apply_cursor_movements(text: &str) -> String {
    let mut replayed = Vec::new();
    let mut sgr = SgrState::none();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if needs_replay(line) {
            let (text, next) = replay_line(line, &sgr);
            replayed.push(text);
            sgr = next;
            continue;
        }
        replayed.push(line.to_string());
        let mut at = 0;
        while let Some(csi) = next_csi(line, at) {
            if csi.final_byte == b'm' {
                sgr = fold_sgr(&sgr, csi.params);
            }
            at = csi.end;
        }
    }
    replayed.join("\n")
}

fn strip_escape_sequences(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != 0x1b {
            let start = index;
            index += 1;
            while index < bytes.len() && bytes[index] != 0x1b {
                index += 1;
            }
            out.push_str(&text[start..index]);
            continue;
        }
        if bytes.get(index + 1) == Some(&b']') {
            index += 2;
            while index < bytes.len() {
                if bytes[index] == 0x07 {
                    index += 1;
                    break;
                }
                if bytes[index] == 0x1b {
                    if bytes.get(index + 1) == Some(&b'\\') {
                        index += 2;
                    }
                    break;
                }
                index += 1;
            }
            continue;
        }
        if bytes.get(index + 1) == Some(&b'[') {
            out.push_str("\u{1b}[");
            index += 2;
            continue;
        }
        // Non-CSI escape: ESC itself, intermediate bytes, and one final byte.
        index += 1;
        while index < bytes.len() && (0x20..=0x2f).contains(&bytes[index]) {
            index += 1;
        }
        if index < bytes.len() && (0x30..=0x7e).contains(&bytes[index]) {
            index += 1;
        }
    }
    out
}

fn remove_inert_controls(text: &str) -> String {
    text.chars()
        .filter(|char| {
            let code = *char as u32;
            !((code <= 0x07)
                || (0x0b..=0x1a).contains(&code)
                || (0x1c..=0x1f).contains(&code)
                || code == 0x7f)
        })
        .collect()
}

/// Remove every escape/control that carries no color after replaying cursor movement.
pub fn sanitize(text: &str) -> String {
    remove_inert_controls(&apply_cursor_movements(&strip_escape_sequences(text)))
}

#[derive(Clone, Debug, Default)]
struct AnserState {
    fg: Option<String>,
    bg: Option<String>,
    decorations: Vec<String>,
}

impl AnserState {
    fn reset(&mut self) {
        self.fg = None;
        self.bg = None;
        self.decorations.clear();
    }

    fn remove_decoration(&mut self, decoration: &str) {
        if let Some(index) = self.decorations.iter().position(|item| item == decoration) {
            self.decorations.remove(index);
        }
    }

    fn apply_sgr(&mut self, params: &str) {
        let codes: Vec<&str> = params.split(';').collect();
        let mut index = 0usize;
        while index < codes.len() {
            let code = codes[index];
            let number = code.parse::<u32>().ok();
            if code.is_empty() || number == Some(0) {
                self.reset();
            } else if let Some(number) = number {
                match number {
                    1 => self.decorations.push("bold".into()),
                    2 => self.decorations.push("dim".into()),
                    3 => self.decorations.push("italic".into()),
                    4 => self.decorations.push("underline".into()),
                    5 => self.decorations.push("blink".into()),
                    7 => self.decorations.push("reverse".into()),
                    8 => self.decorations.push("hidden".into()),
                    9 => self.decorations.push("strikethrough".into()),
                    21 => self.remove_decoration("bold"),
                    22 => {
                        self.remove_decoration("bold");
                        self.remove_decoration("dim");
                    }
                    23 => self.remove_decoration("italic"),
                    24 => self.remove_decoration("underline"),
                    25 => self.remove_decoration("blink"),
                    27 => self.remove_decoration("reverse"),
                    28 => self.remove_decoration("hidden"),
                    29 => self.remove_decoration("strikethrough"),
                    39 => self.fg = None,
                    49 => self.bg = None,
                    30..=37 => self.fg = Some(ANSI_NORMAL[(number % 10) as usize].into()),
                    90..=97 => self.fg = Some(ANSI_BRIGHT[(number % 10) as usize].into()),
                    40..=47 => self.bg = Some(ANSI_NORMAL[(number % 10) as usize].into()),
                    100..=107 => self.bg = Some(ANSI_BRIGHT[(number % 10) as usize].into()),
                    38 | 48 => {
                        let foreground = number == 38;
                        if index + 1 < codes.len() {
                            let mode = codes[index + 1];
                            index += 1;
                            if mode == "5" && index + 1 < codes.len() {
                                index += 1;
                                if let Ok(palette_index) = codes[index].parse::<u8>() {
                                    if let Some(color) = palette_color(palette_index) {
                                        if foreground {
                                            self.fg = Some(color);
                                        } else {
                                            self.bg = Some(color);
                                        }
                                    }
                                }
                            } else if mode == "2" && index + 3 < codes.len() {
                                let r = codes[index + 1].parse::<u8>();
                                let g = codes[index + 2].parse::<u8>();
                                let b = codes[index + 3].parse::<u8>();
                                index += 3;
                                if let (Ok(r), Ok(g), Ok(b)) = (r, g, b) {
                                    let color = format!("{r}, {g}, {b}");
                                    if foreground {
                                        self.fg = Some(color);
                                    } else {
                                        self.bg = Some(color);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            index += 1;
        }
    }
}

#[derive(Clone, Debug)]
struct EmittedChunk {
    content: String,
    state: Option<AnserState>,
}

fn emitted_state(state: &AnserState) -> Option<AnserState> {
    if state.fg.is_none() && state.bg.is_none() && state.decorations.is_empty() {
        return None;
    }
    let mut emitted = state.clone();
    let mut reverse_count = emitted
        .decorations
        .iter()
        .filter(|decoration| decoration.as_str() == "reverse")
        .count();
    emitted
        .decorations
        .retain(|decoration| decoration != "reverse");
    while reverse_count > 0 {
        if emitted.fg.is_none() {
            emitted.fg = Some(ANSI_NORMAL[7].into());
        }
        if emitted.bg.is_none() {
            emitted.bg = Some(ANSI_NORMAL[0].into());
        }
        std::mem::swap(&mut emitted.fg, &mut emitted.bg);
        reverse_count -= 1;
    }
    Some(emitted)
}

fn parse_chunks(text: &str) -> Vec<EmittedChunk> {
    let mut positions = Vec::new();
    let mut search = 0usize;
    while let Some(relative) = text[search..].find("\u{1b}[") {
        let position = search + relative;
        positions.push(position);
        search = position + 2;
    }

    let mut state = AnserState::default();
    let mut chunks = Vec::new();
    let first_end = positions.first().copied().unwrap_or(text.len());
    if !text[..first_end].is_empty() {
        chunks.push(EmittedChunk {
            content: text[..first_end].to_string(),
            state: None,
        });
    }

    for (position_index, position) in positions.iter().copied().enumerate() {
        let end = positions
            .get(position_index + 1)
            .copied()
            .unwrap_or(text.len());
        let chunk = &text[position + 2..end];
        let mut content = chunk;
        let mut chunk_state = None;
        if let Some(csi) = next_csi(&text[position..end], 0) {
            // `next_csi` starts at the ESC. Convert its sequence end into chunk-local text.
            let sequence_len = csi.end;
            content = &chunk[sequence_len - 2..];
            if csi.final_byte == b'm' {
                state.apply_sgr(csi.params);
                chunk_state = emitted_state(&state);
            }
        }
        if !content.is_empty() {
            chunks.push(EmittedChunk {
                content: content.to_string(),
                state: chunk_state,
            });
        }
    }
    chunks
}

/// Resolve one emitted chunk's colors and decorations.
fn resolve_style(state: &AnserState) -> Option<AnsiStyle> {
    let mut style = AnsiStyle::default();
    if let Some(background) = &state.bg {
        style.background_color = Some(format!("rgb({background})"));
    }
    if let Some(foreground) = &state.fg {
        let literal = format!("rgb({foreground})");
        style.color = Some(if state.bg.is_none() {
            let key: String = foreground
                .chars()
                .filter(|char| !char.is_whitespace())
                .collect();
            TOKEN_BY_BASIC_RGB
                .iter()
                .find(|(rgb, _)| *rgb == key)
                .map(|(_, token)| (*token).to_string())
                .unwrap_or(literal)
        } else {
            literal
        });
    }
    for decoration in &state.decorations {
        match decoration.as_str() {
            "bold" => style.font_weight = Some(700),
            "dim" => style.opacity = Some(0.7),
            "italic" => style.font_style = Some("italic".into()),
            "underline" => style.text_decoration = Some("underline".into()),
            "strikethrough" => style.text_decoration = Some("line-through".into()),
            "hidden" => style.visibility = Some("hidden".into()),
            _ => {}
        }
    }
    (!style.is_empty()).then_some(style)
}

/// Parse command output into styled spans grouped by line.
pub fn parse_ansi_lines(text: &str) -> Vec<AnsiLine> {
    let sanitized = sanitize(text);
    let mut lines: Vec<AnsiLine> = vec![Vec::new()];
    for chunk in parse_chunks(&sanitized) {
        let style = chunk.state.as_ref().and_then(resolve_style);
        for (index, part) in chunk.content.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().expect("line vec").push(AnsiSpan {
                    text: part.to_string(),
                    style: style.clone(),
                });
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESC: &str = "\u{1b}";
    const BS: &str = "\u{8}";

    fn sgr(codes: &str, text: &str) -> String {
        format!("{ESC}[{codes}m{text}{ESC}[0m")
    }

    fn only_span(text: &str) -> AnsiSpan {
        let lines = parse_ansi_lines(text);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), 1);
        lines[0][0].clone()
    }

    #[test]
    fn plain_text_and_lines_match_the_web_parser() {
        assert_eq!(
            parse_ansi_lines("hello"),
            vec![vec![AnsiSpan {
                text: "hello".into(),
                style: None
            }]]
        );
        assert_eq!(parse_ansi_lines(""), vec![Vec::<AnsiSpan>::new()]);
        assert_eq!(
            parse_ansi_lines("a\n\nb"),
            vec![
                vec![AnsiSpan {
                    text: "a".into(),
                    style: None
                }],
                vec![],
                vec![AnsiSpan {
                    text: "b".into(),
                    style: None
                }]
            ]
        );
        assert_eq!(only_span("a\tb").text, "a\tb");
    }

    #[test]
    fn basic_and_extended_colors_resolve_exactly() {
        assert_eq!(
            only_span(&sgr("31", "x")).style.and_then(|s| s.color),
            Some("var(--dsw-alias-state-error-primary)".into())
        );
        assert_eq!(
            only_span(&sgr("38;5;208", "x")).style.and_then(|s| s.color),
            Some("rgb(255, 135, 0)".into())
        );
        assert_eq!(
            only_span(&sgr("38;2;10;20;30", "x"))
                .style
                .and_then(|s| s.color),
            Some("rgb(10, 20, 30)".into())
        );
        let style = only_span(&sgr("41;37", "x")).style.expect("style");
        assert_eq!(style.background_color.as_deref(), Some("rgb(187, 0, 0)"));
        assert_eq!(style.color.as_deref(), Some("rgb(255,255,255)"));
    }

    #[test]
    fn cursor_movement_replays_terminal_columns() {
        assert_eq!(only_span("10%\r55%\r100%").text, "100%");
        assert_eq!(only_span("100%\rOK").text, "OK0%");
        assert_eq!(only_span(&format!("abc{BS}{BS}XY")).text, "aXY");
        assert_eq!(only_span(&format!("abc{BS}")).text, "abc");
        assert_eq!(only_span(&format!("100%\r{ESC}[KOK")).text, "OK");
        assert_eq!(only_span("a\tb\rXY").text, "XY      b");
        assert_eq!(only_span("中x\rA").text, "A x");
        assert_eq!(only_span("中x\rab").text, "abx");
        assert_eq!(only_span("e\u{301}x\rYZ").text, "YZ");
        assert_eq!(only_span("A✓B\rXY").text, "XYB");
        assert_eq!(only_span("A😀B\rXY").text, "XY B");
    }

    #[test]
    fn sgr_state_survives_redraws_and_lines() {
        let lines = parse_ansi_lines(&format!("{ESC}[31mabc\rX\nnext"));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0].text, "Xbc");
        assert_eq!(
            lines[0][0].style.as_ref().and_then(|s| s.color.as_deref()),
            Some("var(--dsw-alias-state-error-primary)")
        );
        assert_eq!(lines[1][0].text, "next");
        assert_eq!(
            lines[1][0].style.as_ref().and_then(|s| s.color.as_deref()),
            Some("var(--dsw-alias-state-error-primary)")
        );
    }

    #[test]
    fn decorations_and_reverse_match_anser() {
        assert_eq!(
            only_span(&sgr("9;4", "x"))
                .style
                .and_then(|s| s.text_decoration),
            Some("underline".into())
        );
        let style = only_span(&sgr("31;7", "x")).style.expect("style");
        assert_eq!(style.background_color.as_deref(), Some("rgb(187, 0, 0)"));
        assert_eq!(style.color.as_deref(), Some("rgb(0, 0, 0)"));
    }

    #[test]
    fn non_color_sequences_are_removed() {
        assert_eq!(only_span(&format!("a{ESC}]0;title\u{7}b")).text, "ab");
        assert_eq!(only_span(&format!("x{ESC}(By{ESC}cz")).text, "xyz");
        assert_eq!(only_span("\0ab\u{1f}c\u{7f}").text, "abc");
        assert_eq!(only_span(&format!("{ESC}[2K{ESC}[1Adone")).text, "done");
    }
}
