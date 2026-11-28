//! Patterns of `.gitattributes` lines, matched as Git's wildmatch matches
//! them, transcribed from `packages/experimental/client-ui-forge/src/wildmatch.ts`:
//! `*` and `?` stay within one path segment, `**` between slashes or at either
//! end crosses segments, `[...]` sets take `!` or `^` for negation, ranges, and
//! POSIX classes, `\` makes the next character literal, and every other
//! character, including `(`, `{`, and `+`, is literal. Matching is
//! case-sensitive, as in Git unless `core.ignoreCase` is set, and compares
//! characters where Git compares UTF-8 bytes, so `?` and ranges differ from
//! Git only for characters outside ASCII.
//!
//! The oracle compiles the pattern into a JavaScript regular expression whose
//! `(?!/)` lookahead the Rust `regex` crate cannot represent; this translation
//! executes the identical compiled token stream with a backtracking matcher
//! over UTF-16 code units, which is what the JavaScript expression iterates.

const SLASH: u16 = b'/' as u16;

/// ASCII members of each POSIX class wildmatch accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
}

impl Class {
    fn parse(name: &[u16]) -> Option<Self> {
        let text: String = String::from_utf16_lossy(name);
        Some(match text.as_str() {
            "alnum" => Self::Alnum,
            "alpha" => Self::Alpha,
            "blank" => Self::Blank,
            "cntrl" => Self::Cntrl,
            "digit" => Self::Digit,
            "graph" => Self::Graph,
            "lower" => Self::Lower,
            "print" => Self::Print,
            "punct" => Self::Punct,
            "space" => Self::Space,
            "upper" => Self::Upper,
            "xdigit" => Self::Xdigit,
            _ => return None,
        })
    }

    fn contains(self, unit: u16) -> bool {
        let in_range = |low: u16, high: u16| unit >= low && unit <= high;
        match self {
            Self::Alnum => {
                in_range(b'a' as u16, b'z' as u16)
                    || in_range(b'A' as u16, b'Z' as u16)
                    || in_range(b'0' as u16, b'9' as u16)
            }
            Self::Alpha => in_range(b'a' as u16, b'z' as u16) || in_range(b'A' as u16, b'Z' as u16),
            Self::Blank => unit == b' ' as u16 || unit == b'\t' as u16,
            Self::Cntrl => in_range(0x00, 0x1f) || unit == 0x7f,
            Self::Digit => in_range(b'0' as u16, b'9' as u16),
            Self::Graph => in_range(0x21, 0x7e),
            Self::Lower => in_range(b'a' as u16, b'z' as u16),
            Self::Print => in_range(0x20, 0x7e),
            Self::Punct => {
                in_range(0x21, 0x2f)
                    || in_range(0x3a, 0x40)
                    || in_range(0x5b, 0x60)
                    || in_range(0x7b, 0x7e)
            }
            // `\t-\r` plus the space.
            Self::Space => in_range(0x09, 0x0d) || unit == b' ' as u16,
            Self::Upper => in_range(b'A' as u16, b'Z' as u16),
            Self::Xdigit => {
                in_range(b'0' as u16, b'9' as u16)
                    || in_range(b'a' as u16, b'f' as u16)
                    || in_range(b'A' as u16, b'F' as u16)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Member {
    Single(u16),
    Range(u16, u16),
    Class(Class),
}

impl Member {
    fn contains(self, unit: u16) -> bool {
        match self {
            Self::Single(member) => unit == member,
            Self::Range(start, end) => unit >= start && unit <= end,
            Self::Class(class) => class.contains(unit),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Literal(u16),
    /// `?` — one unit other than `/`.
    Question,
    /// `*` — units other than `/`.
    Star,
    /// A crossing `**` — any units.
    CrossStar,
    /// A crossing `**/` — any units ending in `/`, or nothing.
    CrossStarSlash,
    Set {
        negated: bool,
        members: Vec<Member>,
    },
}

/// Translate a bracket expression that starts at `pattern[start]`, which is
/// `[`. Returns the set members and the index of the closing `]`, or `None`
/// for an unterminated set or an unknown class, which wildmatch treats as
/// matching nothing.
fn bracket(pattern: &[u16], start: usize) -> Option<(bool, Vec<Member>, usize)> {
    let mut index = start + 1;
    let negated = pattern.get(index).copied() == Some(b'!' as u16)
        || pattern.get(index).copied() == Some(b'^' as u16);
    if negated {
        index += 1;
    }
    let mut members: Vec<Member> = Vec::new();
    // The first character, even `]`, is a member, so the set closes at a
    // later `]`.
    let mut first = true;
    while first || pattern.get(index).copied() != Some(b']' as u16) {
        let mut char = match pattern.get(index).copied() {
            Some(unit) => unit,
            None => return None,
        };
        if char == b'[' as u16 && pattern.get(index + 1).copied() == Some(b':' as u16) {
            // A class runs to the next `]`, which must follow `:`; otherwise
            // the `[` is a member.
            let mut close = index + 2;
            loop {
                match pattern.get(close).copied() {
                    Some(unit) if unit == b']' as u16 => break,
                    Some(_) => close += 1,
                    None => return None,
                }
            }
            if close > index + 2 && pattern.get(close - 1).copied() == Some(b':' as u16) {
                let class = Class::parse(&pattern[index + 2..close - 1])?;
                members.push(Member::Class(class));
                index = close;
                first = false;
                index += 1;
                continue;
            }
        }
        if char == b'\\' as u16 {
            index += 1;
            char = match pattern.get(index).copied() {
                Some(unit) => unit,
                None => return None,
            };
        }
        let to = pattern.get(index + 2).copied();
        if pattern.get(index + 1).copied() == Some(b'-' as u16)
            && to.is_some()
            && to != Some(b']' as u16)
        {
            index += 2;
            let mut end = to.unwrap_or(0);
            if end == b'\\' as u16 {
                index += 1;
                end = match pattern.get(index).copied() {
                    Some(unit) => unit,
                    None => return None,
                };
            }
            // A range whose end precedes its start matches only its start.
            members.push(if char <= end {
                Member::Range(char, end)
            } else {
                Member::Single(char)
            });
            first = false;
            index += 1;
            continue;
        }
        members.push(Member::Single(char));
        first = false;
        index += 1;
    }
    Some((negated, members, index))
}

/// A compiled `.gitattributes` pattern.
#[derive(Clone, Debug)]
pub struct Wildmatch {
    tokens: Vec<Token>,
}

impl Wildmatch {
    /// Whether the pattern applies to the text.
    pub fn matches(&self, text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        matches_tokens(&self.tokens, &units, 0, 0)
    }
}

fn matches_tokens(tokens: &[Token], text: &[u16], ti: usize, xi: usize) -> bool {
    if ti == tokens.len() {
        return xi == text.len();
    }
    match &tokens[ti] {
        Token::Literal(literal) => {
            text.get(xi).copied() == Some(*literal) && matches_tokens(tokens, text, ti + 1, xi + 1)
        }
        Token::Question => {
            matches!(text.get(xi), Some(&unit) if unit != SLASH)
                && matches_tokens(tokens, text, ti + 1, xi + 1)
        }
        Token::Star => {
            let mut end = xi;
            loop {
                if matches_tokens(tokens, text, ti + 1, end) {
                    return true;
                }
                match text.get(end) {
                    Some(&unit) if unit != SLASH => end += 1,
                    _ => return false,
                }
            }
        }
        Token::CrossStar => (xi..=text.len()).any(|end| matches_tokens(tokens, text, ti + 1, end)),
        Token::CrossStarSlash => {
            if matches_tokens(tokens, text, ti + 1, xi) {
                return true;
            }
            // `.*/` consumes any run that ends at a slash.
            (xi..text.len()).any(|slash| {
                text[slash] == SLASH && matches_tokens(tokens, text, ti + 1, slash + 1)
            })
        }
        Token::Set { negated, members } => {
            let unit = match text.get(xi).copied() {
                Some(unit) if unit != SLASH => unit,
                _ => return false,
            };
            let contained = members.iter().any(|member| member.contains(unit));
            if contained == *negated {
                return false;
            }
            matches_tokens(tokens, text, ti + 1, xi + 1)
        }
    }
}

/// Compile one `.gitattributes` pattern, without the leading `/` that anchors
/// it, into a test of a path.
///
/// * `pattern` — the pattern as written, which the caller has checked is not
///   quoted, negated, or a directory.
///
/// Returns the compiled pattern, or `None` for a pattern that can match
/// nothing.
pub fn wildmatch(pattern: &str) -> Option<Wildmatch> {
    let units: Vec<u16> = pattern.encode_utf16().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < units.len() {
        let char = units[index];
        if char == b'\\' as u16 {
            let next = units.get(index + 1).copied()?;
            tokens.push(Token::Literal(next));
            index += 2;
        } else if char == b'?' as u16 {
            tokens.push(Token::Question);
            index += 1;
        } else if char == b'*' as u16 {
            let mut last = index;
            while units.get(last + 1).copied() == Some(b'*' as u16) {
                last += 1;
            }
            let after = units.get(last + 1).copied();
            let crossing = last > index
                && (index == 0 || units[index - 1] == SLASH)
                && (after.is_none() || after == Some(SLASH));
            if crossing && after == Some(SLASH) {
                // `**/` also matches no directory at all.
                tokens.push(Token::CrossStarSlash);
                index = last + 2;
            } else {
                tokens.push(if crossing {
                    Token::CrossStar
                } else {
                    Token::Star
                });
                index = last + 1;
            }
        } else if char == b'[' as u16 {
            let (negated, members, end) = bracket(&units, index)?;
            tokens.push(Token::Set { negated, members });
            index = end + 1;
        } else {
            tokens.push(Token::Literal(char));
            index += 1;
        }
    }
    Some(Wildmatch { tokens })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        wildmatch(pattern).map_or(false, |compiled| compiled.matches(text))
    }

    #[test]
    fn literals_and_stars() {
        assert!(matches("*.rs", "main.rs"));
        assert!(!matches("*.rs", "src/main.rs"));
        assert!(matches("src/*.rs", "src/main.rs"));
        assert!(!matches("src/*.rs", "src/deep/main.rs"));
        assert!(matches("src/**/main.rs", "src/deep/deeper/main.rs"));
        assert!(matches("**/main.rs", "main.rs"));
        assert!(matches("**/main.rs", "a/b/main.rs"));
        assert!(matches("a/**", "a/b/c"));
        assert!(matches("a/**/c", "a/c"));
        assert!(matches("a/**/c", "a/b/c"));
        assert!(!matches("a/**/c", "a/b/d"));
    }

    #[test]
    fn question_marks() {
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
        assert!(!matches("a?c", "a/c"));
        assert!(matches("a?c", "a\nc"));
    }

    #[test]
    fn bracket_sets() {
        assert!(matches("a[bc]d", "abd"));
        assert!(matches("a[!bc]d", "axd"));
        assert!(!matches("a[!bc]d", "abd"));
        assert!(matches("a[^bc]d", "axd"));
        assert!(!matches("a[bc]d", "a/d"));
        assert!(!matches("a[!bc]d", "a/d"));
        assert!(matches("a[]bc]d", "a]d"));
        assert!(matches("a[a-c]d", "abd"));
        assert!(!matches("a[c-a]d", "abd"));
        // A reversed range matches only its start.
        assert!(matches("a[c-a]d", "acd"));
        assert!(matches("a[[:digit:]]d", "a5d"));
        assert!(!matches("a[[:digit:]]d", "axd"));
        assert!(matches("a[[:space:]]d", "a d"));
        assert!(matches("a[\\]]d", "a]d"));
    }

    #[test]
    fn escapes_and_literals() {
        assert!(matches("a\\*b", "a*b"));
        assert!(!matches("a\\*b", "axb"));
        assert!(matches("a+b(c){d}", "a+b(c){d}"));
        assert!(wildmatch("a\\").is_none());
        assert!(wildmatch("a[").is_none());
        assert!(wildmatch("a[[:nosuch:]]").is_none());
    }

    #[test]
    fn star_run_edge_cases() {
        // `**` not bracketed by slashes is a plain segment star.
        assert!(!matches("a**b", "a/b"));
        assert!(matches("a**b", "axxb"));
        // Leading crossing `**` without a trailing slash.
        assert!(matches("**", "a/b/c"));
        assert!(matches("**", "x"));
        // Trailing `/**` crosses everything after.
        assert!(matches("a/**", "a/"));
        assert!(!matches("a/**", "a"));
    }
}
