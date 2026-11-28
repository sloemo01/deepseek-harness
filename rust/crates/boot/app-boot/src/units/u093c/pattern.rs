//! Conservative compatibility checks between native RegExp validation and
//! Unicode JSON Schema patterns.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/pattern.ts`. The oracle
//! parses with `@eslint-community/regexpp` in both Unicode modes and compares
//! the serialized ASTs. This module implements the same decision over a native
//! ECMAScript regular-expression parser: the AST node kinds are exactly those
//! the portability analysis inspects, and the structural comparison plays the
//! role of the oracle's signature equality. The parser rejects invalid Unicode
//! syntax (lone `{`/`}`/`]`, invalid identity escapes, malformed class ranges)
//! in Unicode mode while accepting Annex-B lenient forms in non-Unicode mode,
//! so mode-sensitive syntax compares unequal exactly when the two parses
//! diverge.

/// One parsed pattern alternative element, reduced to the node kinds the
/// portability analysis inspects.
#[derive(Debug, Clone, PartialEq)]
enum Node {
    /// A single character by code point value.
    Character(u32),
    /// `[...]`; elements are characters, ranges, and class escapes.
    CharacterClass {
        negate: bool,
        elements: Vec<ClassElement>,
    },
    /// `\d` `\D` `\s` `\S` `\w` `\W` `.` or a unicode property escape.
    CharacterSet { kind: SetKind, negate: bool },
    /// A quantified element; `max` of `u32::MAX` models `Infinity`.
    Quantifier {
        min: u32,
        max: u32,
        element: Box<Node>,
    },
    /// `^` `$` `\b` `\B` or a lookaround assertion.
    Assertion(AssertionKind),
    /// A capturing or non-capturing group; never BMP-only.
    Group,
    /// A backreference; never BMP-only.
    Backreference,
}

#[derive(Debug, Clone, PartialEq)]
enum ClassElement {
    Character(u32),
    Range(u32, u32),
    Set { kind: SetKind, negate: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetKind {
    Digit,
    Space,
    Word,
    Any,
    Property,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssertionKind {
    Start,
    End,
    Word,
    Lookaround,
}

const INFINITY: u32 = u32::MAX;

#[derive(PartialEq)]
struct Alternative {
    elements: Vec<Node>,
}

#[derive(PartialEq)]
struct Pattern {
    alternatives: Vec<Alternative>,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    unicode: bool,
}

/// Syntax error in the pattern under the active parse mode.
#[derive(Debug)]
struct ParseError;

type ParseResult<T> = Result<T, ParseError>;

impl Parser {
    fn new(source: &str, unicode: bool) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            unicode,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn expect(&mut self, ch: char) -> ParseResult<()> {
        if self.bump() == Some(ch) {
            Ok(())
        } else {
            Err(ParseError)
        }
    }

    fn parse_pattern(&mut self) -> ParseResult<Pattern> {
        let mut alternatives = vec![self.parse_alternative()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alternatives.push(self.parse_alternative()?);
        }
        if self.pos != self.chars.len() {
            return Err(ParseError);
        }
        Ok(Pattern { alternatives })
    }

    fn parse_alternative(&mut self) -> ParseResult<Alternative> {
        let mut elements = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            let element = self.parse_quantifier(atom)?;
            elements.push(element);
        }
        Ok(Alternative { elements })
    }

    fn parse_quantifier(&mut self, atom: Node) -> ParseResult<Node> {
        let Some(ch) = self.peek() else {
            return Ok(atom);
        };
        let (min, max) = match ch {
            '*' => {
                self.pos += 1;
                (0, INFINITY)
            }
            '+' => {
                self.pos += 1;
                (1, INFINITY)
            }
            '?' => {
                self.pos += 1;
                (0, 1)
            }
            '{' => {
                // Try a braced quantifier; in non-unicode mode a malformed brace
                // is a literal character, in unicode mode a syntax error.
                let save = self.pos;
                match self.try_braced_quantifier() {
                    Ok(bounds) => bounds,
                    Err(ParseError) => {
                        self.pos = save;
                        if self.unicode {
                            return Err(ParseError);
                        }
                        return Ok(atom);
                    }
                }
            }
            _ => return Ok(atom),
        };
        // Lazy suffix does not change acceptance.
        if self.peek() == Some('?') {
            self.pos += 1;
        }
        if min > max {
            return Err(ParseError);
        }
        Ok(Node::Quantifier {
            min,
            max,
            element: Box::new(atom),
        })
    }

    fn try_braced_quantifier(&mut self) -> ParseResult<(u32, u32)> {
        self.expect('{')?;
        let min = self.parse_decimal()?;
        let max = if self.peek() == Some(',') {
            self.pos += 1;
            if self.peek() == Some('}') {
                INFINITY
            } else {
                self.parse_decimal()?
            }
        } else {
            min
        };
        self.expect('}')?;
        Ok((min, max))
    }

    fn parse_decimal(&mut self) -> ParseResult<u32> {
        let start = self.pos;
        let mut value: u64 = 0;
        while let Some(ch) = self.peek() {
            if !ch.is_ascii_digit() {
                break;
            }
            value = value
                .saturating_mul(10)
                .saturating_add(ch as u64 - '0' as u64);
            self.pos += 1;
        }
        if self.pos == start || value > u32::MAX as u64 {
            return Err(ParseError);
        }
        Ok(value as u32)
    }

    fn parse_atom(&mut self) -> ParseResult<Node> {
        let ch = self.peek().ok_or(ParseError)?;
        match ch {
            '^' => {
                self.pos += 1;
                Ok(Node::Assertion(AssertionKind::Start))
            }
            '$' => {
                self.pos += 1;
                Ok(Node::Assertion(AssertionKind::End))
            }
            '.' => {
                self.pos += 1;
                Ok(Node::CharacterSet {
                    kind: SetKind::Any,
                    negate: false,
                })
            }
            '(' => self.parse_group(),
            '[' => self.parse_class(),
            '\\' => self.parse_escape(false).map(|element| match element {
                Escape::Node(node) => node,
                // Ranges are only constructed by class parsing, never by escapes.
                Escape::ClassElement(ClassElement::Character(value)) => Node::Character(value),
                Escape::ClassElement(ClassElement::Set { kind, negate }) => {
                    Node::CharacterSet { kind, negate }
                }
                Escape::ClassElement(ClassElement::Range(low, _)) => Node::Character(low),
            }),
            ')' | '|' => Err(ParseError),
            ']' | '}' if self.unicode => Err(ParseError),
            '*' | '+' | '?' => Err(ParseError),
            '{' if self.unicode => Err(ParseError),
            _ => {
                self.pos += 1;
                Ok(Node::Character(ch as u32))
            }
        }
    }

    fn parse_group(&mut self) -> ParseResult<Node> {
        self.expect('(')?;
        if self.peek() == Some('?') {
            self.pos += 1;
            match self.peek() {
                Some(':') => {
                    self.pos += 1;
                    self.parse_group_body()?;
                    return Ok(Node::Group);
                }
                Some('=') | Some('!') => {
                    self.pos += 1;
                    self.parse_group_body()?;
                    return Ok(Node::Assertion(AssertionKind::Lookaround));
                }
                Some('<') => {
                    self.pos += 1;
                    match self.peek() {
                        Some('=') | Some('!') => {
                            self.pos += 1;
                            self.parse_group_body()?;
                            return Ok(Node::Assertion(AssertionKind::Lookaround));
                        }
                        _ => {
                            // Named capture group: consume the name.
                            while let Some(ch) = self.peek() {
                                if ch == '>' {
                                    break;
                                }
                                self.pos += 1;
                            }
                            self.expect('>')?;
                            self.parse_group_body()?;
                            return Ok(Node::Group);
                        }
                    }
                }
                _ => return Err(ParseError),
            }
        }
        self.parse_group_body()?;
        Ok(Node::Group)
    }

    fn parse_group_body(&mut self) -> ParseResult<()> {
        loop {
            match self.peek() {
                None => return Err(ParseError),
                Some(')') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('|') => {
                    self.pos += 1;
                }
                _ => {
                    let atom = self.parse_atom()?;
                    let _ = self.parse_quantifier(atom)?;
                }
            }
        }
    }

    fn parse_class(&mut self) -> ParseResult<Node> {
        self.expect('[')?;
        let negate = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut elements = Vec::new();
        let mut first = true;
        loop {
            let ch = self.peek().ok_or(ParseError)?;
            if ch == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let low = self.parse_class_element()?;
            if self.peek() == Some('-') && self.peek_at(1) != Some(']') && self.peek_at(1).is_some()
            {
                self.pos += 1;
                let high = self.parse_class_element()?;
                match (&low, &high) {
                    (ClassElement::Character(a), ClassElement::Character(b)) => {
                        if a > b {
                            return Err(ParseError);
                        }
                        elements.push(ClassElement::Range(*a, *b));
                    }
                    // Ranges from class escapes are a unicode-mode error; in
                    // annex-B they degrade to literals, which changes the parse.
                    _ => {
                        if self.unicode {
                            return Err(ParseError);
                        }
                        elements.push(low);
                        elements.push(ClassElement::Character('-' as u32));
                        elements.push(high);
                    }
                }
            } else {
                elements.push(low);
            }
        }
        Ok(Node::CharacterClass { negate, elements })
    }

    fn parse_class_element(&mut self) -> ParseResult<ClassElement> {
        let ch = self.peek().ok_or(ParseError)?;
        if ch == '\\' {
            return match self.parse_escape(true)? {
                Escape::ClassElement(element) => Ok(element),
                Escape::Node(Node::Character(value)) => Ok(ClassElement::Character(value)),
                Escape::Node(Node::CharacterSet { kind, negate }) => {
                    Ok(ClassElement::Set { kind, negate })
                }
                Escape::Node(_) => Err(ParseError),
            };
        }
        if ch == '[' || ch == ']' {
            // In class-position unicode mode would require escaping; annex-B
            // treats them literally. The character value is identical either way.
        }
        self.pos += 1;
        Ok(ClassElement::Character(ch as u32))
    }

    fn parse_escape(&mut self, in_class: bool) -> ParseResult<Escape> {
        self.expect('\\')?;
        let ch = self.peek().ok_or(ParseError)?;
        let character = |value: u32| {
            if in_class {
                Escape::ClassElement(ClassElement::Character(value))
            } else {
                Escape::Node(Node::Character(value))
            }
        };
        let set = |kind: SetKind, negate: bool| {
            if in_class {
                Escape::ClassElement(ClassElement::Set { kind, negate })
            } else {
                Escape::Node(Node::CharacterSet { kind, negate })
            }
        };
        match ch {
            'd' => {
                self.pos += 1;
                Ok(set(SetKind::Digit, false))
            }
            'D' => {
                self.pos += 1;
                Ok(set(SetKind::Digit, true))
            }
            's' => {
                self.pos += 1;
                Ok(set(SetKind::Space, false))
            }
            'S' => {
                self.pos += 1;
                Ok(set(SetKind::Space, true))
            }
            'w' => {
                self.pos += 1;
                Ok(set(SetKind::Word, false))
            }
            'W' => {
                self.pos += 1;
                Ok(set(SetKind::Word, true))
            }
            'b' if !in_class => {
                self.pos += 1;
                Ok(Escape::Node(Node::Assertion(AssertionKind::Word)))
            }
            'B' if !in_class => {
                self.pos += 1;
                // \B is a negated word assertion; the oracle's bmpOnly treats
                // every word assertion the same, so the kind is shared.
                Ok(Escape::Node(Node::Assertion(AssertionKind::Word)))
            }
            'b' if in_class => {
                self.pos += 1;
                Ok(character(0x08))
            }
            'f' => {
                self.pos += 1;
                Ok(character(0x0c))
            }
            'n' => {
                self.pos += 1;
                Ok(character(0x0a))
            }
            'r' => {
                self.pos += 1;
                Ok(character(0x0d))
            }
            't' => {
                self.pos += 1;
                Ok(character(0x09))
            }
            'v' => {
                self.pos += 1;
                Ok(character(0x0b))
            }
            '0' => {
                self.pos += 1;
                if self.peek().is_some_and(|next| next.is_ascii_digit()) {
                    if self.unicode {
                        // Legacy octal is a unicode-mode syntax error.
                        return Err(ParseError);
                    }
                    // Annex-B legacy octal: consume octal digits into the value.
                    let mut value: u32 = 0;
                    while let Some(next) = self.peek() {
                        if !('0'..='7').contains(&next) {
                            break;
                        }
                        value = (value * 8 + next as u32 - '0' as u32).min(0x110000);
                        self.pos += 1;
                    }
                    return Ok(character(value));
                }
                Ok(character(0))
            }
            'c' => {
                self.pos += 1;
                if let Some(letter) = self.peek() {
                    if letter.is_ascii_alphabetic() {
                        self.pos += 1;
                        let value = (letter as u32) % 32;
                        return Ok(character(value));
                    }
                }
                if self.unicode {
                    return Err(ParseError);
                }
                Ok(character('c' as u32))
            }
            'x' => {
                self.pos += 1;
                let save = self.pos;
                match self.parse_hex(2) {
                    Ok(value) => Ok(character(value)),
                    Err(_) if self.unicode => Err(ParseError),
                    Err(_) => {
                        // Annex-B rescans the escape as the identity character.
                        self.pos = save;
                        Ok(character('x' as u32))
                    }
                }
            }
            'u' => {
                self.pos += 1;
                if self.unicode && self.peek() == Some('{') {
                    self.pos += 1;
                    let mut value: u32 = 0;
                    let start = self.pos;
                    while let Some(hex) = self.peek() {
                        if !hex.is_ascii_hexdigit() {
                            break;
                        }
                        value = value
                            .checked_mul(16)
                            .and_then(|v| v.checked_add(hex.to_digit(16).unwrap_or(0)))
                            .unwrap_or(0x11_0000);
                        self.pos += 1;
                        if value > 0x10_ffff {
                            return Err(ParseError);
                        }
                    }
                    if self.pos == start {
                        return Err(ParseError);
                    }
                    self.expect('}')?;
                    return Ok(character(value));
                }
                let save = self.pos;
                match self.parse_hex(4) {
                    Ok(value) => Ok(character(value)),
                    Err(_) if self.unicode => Err(ParseError),
                    Err(_) => {
                        self.pos = save;
                        Ok(character('u' as u32))
                    }
                }
            }
            'p' | 'P' if self.unicode => {
                self.pos += 1;
                // Unicode property escape: consume {\w+} or {\w+=\w+}.
                self.expect('{')?;
                while let Some(inner) = self.peek() {
                    if inner == '}' {
                        break;
                    }
                    if !inner.is_ascii_alphanumeric() && inner != '=' && inner != '_' {
                        return Err(ParseError);
                    }
                    self.pos += 1;
                }
                self.expect('}')?;
                Ok(set(SetKind::Property, ch == 'P'))
            }
            '1'..='9' if !in_class => {
                // Backreference (or legacy octal in annex-B); either way the node
                // is never BMP-only, but the kind must not collide with characters.
                self.pos += 1;
                while self.peek().is_some_and(|next| next.is_ascii_digit()) {
                    self.pos += 1;
                }
                Ok(Escape::Node(Node::Backreference))
            }
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => {
                self.pos += 1;
                Ok(character(ch as u32))
            }
            _ if self.unicode => Err(ParseError),
            // Annex-B identity escape: the character itself.
            _ => {
                self.pos += 1;
                Ok(character(ch as u32))
            }
        }
    }

    fn parse_hex(&mut self, count: usize) -> ParseResult<u32> {
        let mut value: u32 = 0;
        for _ in 0..count {
            let ch = self.peek().ok_or(ParseError)?;
            let digit = ch.to_digit(16).ok_or(ParseError)?;
            if !ch.is_ascii_hexdigit() {
                return Err(ParseError);
            }
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }
}

enum Escape {
    Node(Node),
    ClassElement(ClassElement),
}

fn is_bmp_character(value: u32) -> bool {
    value <= 0xffff && !(0xd800..=0xdfff).contains(&value)
}

fn bmp_only(node: &Node) -> bool {
    match node {
        Node::Character(value) => is_bmp_character(*value),
        Node::CharacterClass { negate, elements } => {
            !negate
                && elements.iter().all(|element| match element {
                    ClassElement::Character(value) => is_bmp_character(*value),
                    ClassElement::Range(min, max) => {
                        is_bmp_character(*min)
                            && is_bmp_character(*max)
                            && (*max < 0xd800 || *min > 0xdfff)
                    }
                    ClassElement::Set { kind, negate } => {
                        matches!(kind, SetKind::Digit | SetKind::Space | SetKind::Word) && !negate
                    }
                })
        }
        Node::CharacterSet { kind, negate } => {
            matches!(kind, SetKind::Digit | SetKind::Space | SetKind::Word) && !negate
        }
        Node::Quantifier { element, .. } => bmp_only(element),
        Node::Assertion(kind) => matches!(
            kind,
            AssertionKind::Start | AssertionKind::End | AssertionKind::Word
        ),
        _ => false,
    }
}

fn broad_set(node: &Node) -> bool {
    match node {
        Node::CharacterSet { kind, negate } => {
            *kind == SetKind::Any
                || (matches!(kind, SetKind::Digit | SetKind::Space | SetKind::Word) && *negate)
        }
        _ => false,
    }
}

fn portable_alternative(alternative: &Alternative) -> bool {
    // A lone, unanchored broad set asks only whether a matching character exists.
    if alternative.elements.len() == 1 && alternative.elements.iter().any(broad_set) {
        return true;
    }
    let mut broad_repetitions = 0u32;
    let word_assertion = alternative
        .elements
        .iter()
        .any(|element| matches!(element, Node::Assertion(AssertionKind::Word)));
    alternative.elements.iter().all(|element| {
        if let Node::Quantifier {
            min,
            max,
            element: inner,
        } = element
        {
            if *max == INFINITY && *min <= 1 && broad_set(inner) {
                // Word assertions and multiple broad groups can observe a surrogate pair's midpoint.
                broad_repetitions += 1;
                return !word_assertion && broad_repetitions == 1;
            }
        }
        bmp_only(element)
    })
}

fn parse_pattern(source: &str, unicode: bool) -> Result<Pattern, ParseError> {
    let mut parser = Parser::new(source, unicode);
    parser.parse_pattern()
}

/// Compatibility predicate created once and reused across patterns, mirroring
/// the closure returned by `createPatternCheck`. Parsing never executes the
/// regular expression against config values.
#[derive(Debug, Default, Clone, Copy)]
pub struct PatternCheck;

impl PatternCheck {
    pub fn new() -> Self {
        Self
    }

    /// Whether a pattern can retain native acceptance under Unicode regex semantics.
    /// Unrecognized flagless syntax stays explicitly partial rather than becoming
    /// a misleading constraint.
    pub fn is_portable(&self, source: &str, flags: Option<&str>) -> bool {
        let flags = flags.unwrap_or("");
        if flags != "" && flags != "u" {
            return false;
        }
        let Ok(unicode) = parse_pattern(source, true) else {
            return false;
        };
        if flags == "u" {
            return true;
        }
        let Ok(native) = parse_pattern(source, false) else {
            // A valid unicode pattern that Annex-B rejects cannot exist in
            // practice; failure stays conservative.
            return false;
        };
        native == unicode && unicode.alternatives.iter().all(portable_alternative)
    }
}

/// Convenience free function over [`PatternCheck`].
pub fn is_portable_pattern(source: &str, flags: Option<&str>) -> bool {
    PatternCheck::new().is_portable(source, flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_bmp_patterns_are_portable() {
        assert!(is_portable_pattern("^abc$", None));
        assert!(is_portable_pattern("[a-z0-9]+", None));
        assert!(is_portable_pattern("\\d+\\.\\d+", None));
        assert!(is_portable_pattern("", None));
    }

    #[test]
    fn broad_sets_are_portable_only_when_unanchored() {
        assert!(is_portable_pattern(".", None));
        assert!(is_portable_pattern("\\D", None));
        assert!(is_portable_pattern(".*", None));
        assert!(!is_portable_pattern("\\b.*", None));
        assert!(!is_portable_pattern(".*.*", None));
    }

    #[test]
    fn unicode_only_syntax_is_not_portable_flagless() {
        assert!(!is_portable_pattern("\\u{1f600}", None));
        assert!(is_portable_pattern("\\u{1f600}", Some("u")));
        assert!(!is_portable_pattern("\\p{ASCII}", Some("u")));
    }

    #[test]
    fn groups_and_backreferences_are_not_bmp_only() {
        assert!(!is_portable_pattern("(abc)", None));
        assert!(!is_portable_pattern("(?:abc)", None));
        assert!(!is_portable_pattern("(?=abc)", None));
    }

    #[test]
    fn negated_classes_and_astral_chars_are_not_portable() {
        assert!(!is_portable_pattern("[^a]", None));
        assert!(is_portable_pattern("\\S", None));
        assert!(!is_portable_pattern("a\\Sc", None));
    }

    #[test]
    fn invalid_unicode_syntax_is_rejected() {
        assert!(!is_portable_pattern("\\", None));
        assert!(!is_portable_pattern("[z-a]", None));
        assert!(!is_portable_pattern("x{2,1}", None));
    }

    #[test]
    fn flags_other_than_u_are_rejected() {
        assert!(!is_portable_pattern("abc", Some("i")));
        assert!(!is_portable_pattern("abc", Some("g")));
    }
}
