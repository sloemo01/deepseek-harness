//! Small regular-expression engine covering the fixed persisted-output patterns
//! used by this UI unit.
//!
//! The source package uses JavaScript/regular expressions only as a parsing
//! convenience. Keeping this engine internal avoids widening the crate's shared
//! dependency surface while preserving the exact pattern semantics needed here:
//! literals, character classes, alternation, captures, greedy/lazy repetition,
//! anchors, and multiline starts.

use std::borrow::Cow;

#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    Class {
        negated: bool,
        atoms: Vec<ClassAtom>,
    },
    Start {
        line: bool,
    },
    End {
        line: bool,
    },
    WordBoundary,
    Save(usize),
    Split(usize, usize),
    Jump(usize),
    Match,
}

#[derive(Clone, Debug)]
enum ClassAtom {
    Char(char),
    Range(char, char),
    Digit(bool),
    Space(bool),
    Word(bool),
}

#[derive(Clone, Debug)]
enum Ast {
    Empty,
    Literal(char),
    Any,
    Class {
        negated: bool,
        atoms: Vec<ClassAtom>,
    },
    Start,
    End,
    WordBoundary,
    Group(Option<usize>, Box<Ast>),
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat(Box<Ast>, usize, Option<usize>, bool),
}

pub struct Regex {
    program: Vec<Inst>,
    capture_slots: usize,
    anchored: bool,
}

pub struct Match<'h> {
    text: &'h str,
    start: usize,
    end: usize,
}

impl<'h> Match<'h> {
    pub fn start(&self) -> usize {
        self.start
    }
    pub fn end(&self) -> usize {
        self.end
    }
    pub fn as_str(&self) -> &'h str {
        &self.text[self.start..self.end]
    }
}

pub struct Captures<'h> {
    text: &'h str,
    spans: Vec<Option<(usize, usize)>>,
}

impl<'h> Captures<'h> {
    pub fn get(&self, index: usize) -> Option<Match<'h>> {
        let (start, end) = self.spans.get(index).copied().flatten()?;
        Some(Match {
            text: self.text,
            start,
            end,
        })
    }
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    group_count: usize,
    multiline: bool,
    _source: &'a str,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        let mut chars: Vec<char> = source.chars().collect();
        let mut multiline = false;
        let pos = 0;
        if source.starts_with("(?m)") {
            multiline = true;
            chars.drain(..4);
        }
        Self {
            chars,
            pos,
            group_count: 0,
            multiline,
            _source: source,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn take(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn parse(&mut self) -> Result<Ast, ()> {
        let ast = self.parse_alt()?;
        if self.pos != self.chars.len() {
            return Err(());
        }
        Ok(ast)
    }

    fn parse_alt(&mut self) -> Result<Ast, ()> {
        let mut parts = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            parts.push(self.parse_concat()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Ast::Alt(parts)
        })
    }

    fn parse_concat(&mut self) -> Result<Ast, ()> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            nodes.push(self.parse_quantifier(atom)?);
        }
        Ok(if nodes.is_empty() {
            Ast::Empty
        } else if nodes.len() == 1 {
            nodes.remove(0)
        } else {
            Ast::Concat(nodes)
        })
    }

    fn parse_quantifier(&mut self, atom: Ast) -> Result<Ast, ()> {
        let mut result = atom;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    (0, None)
                }
                Some('+') => {
                    self.pos += 1;
                    (1, None)
                }
                Some('?') => {
                    self.pos += 1;
                    (0, Some(1))
                }
                Some('{') => {
                    let save = self.pos;
                    self.pos += 1;
                    let mut first = String::new();
                    while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                        first.push(self.take().unwrap());
                    }
                    if first.is_empty() {
                        self.pos = save;
                        break;
                    }
                    let min = first.parse().map_err(|_| ())?;
                    let max = if self.peek() == Some(',') {
                        self.pos += 1;
                        let mut second = String::new();
                        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                            second.push(self.take().unwrap());
                        }
                        if second.is_empty() {
                            None
                        } else {
                            Some(second.parse().map_err(|_| ())?)
                        }
                    } else {
                        Some(min)
                    };
                    if self.take() != Some('}') {
                        return Err(());
                    }
                    (min, max)
                }
                _ => break,
            };
            let greedy = if self.peek() == Some('?') {
                self.pos += 1;
                false
            } else {
                true
            };
            result = Ast::Repeat(Box::new(result), min, max, greedy);
        }
        Ok(result)
    }

    fn parse_atom(&mut self) -> Result<Ast, ()> {
        match self.take().ok_or(())? {
            '^' => Ok(Ast::Start),
            '$' => Ok(Ast::End),
            '.' => Ok(Ast::Any),
            '(' => {
                let capture = if self.peek() == Some('?') {
                    self.pos += 1;
                    if self.take() != Some(':') {
                        return Err(());
                    }
                    None
                } else {
                    self.group_count += 1;
                    Some(self.group_count)
                };
                let inner = self.parse_alt()?;
                if self.take() != Some(')') {
                    return Err(());
                }
                Ok(Ast::Group(capture, Box::new(inner)))
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(false),
            c => Ok(Ast::Literal(c)),
        }
    }

    fn parse_escape(&mut self, in_class: bool) -> Result<Ast, ()> {
        let c = self.take().ok_or(())?;
        let atom = match c {
            'd' => ClassAtom::Digit(false),
            'D' => ClassAtom::Digit(true),
            's' => ClassAtom::Space(false),
            'S' => ClassAtom::Space(true),
            'w' => ClassAtom::Word(false),
            'W' => ClassAtom::Word(true),
            'n' => return Ok(Ast::Literal('\n')),
            'r' => return Ok(Ast::Literal('\r')),
            't' => return Ok(Ast::Literal('\t')),
            'b' if !in_class => return Ok(Ast::WordBoundary),
            other => return Ok(Ast::Literal(other)),
        };
        if in_class {
            // Caller unwraps class atoms through literal_class_escape; this path is unreachable.
            Ok(Ast::Class {
                negated: false,
                atoms: vec![atom],
            })
        } else {
            Ok(Ast::Class {
                negated: false,
                atoms: vec![atom],
            })
        }
    }

    fn class_escape(&mut self) -> Result<ClassAtom, ()> {
        match self.take().ok_or(())? {
            'd' => Ok(ClassAtom::Digit(false)),
            'D' => Ok(ClassAtom::Digit(true)),
            's' => Ok(ClassAtom::Space(false)),
            'S' => Ok(ClassAtom::Space(true)),
            'w' => Ok(ClassAtom::Word(false)),
            'W' => Ok(ClassAtom::Word(true)),
            'n' => Ok(ClassAtom::Char('\n')),
            'r' => Ok(ClassAtom::Char('\r')),
            't' => Ok(ClassAtom::Char('\t')),
            other => Ok(ClassAtom::Char(other)),
        }
    }

    fn parse_class(&mut self) -> Result<Ast, ()> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut atoms = Vec::new();
        let mut first = true;
        loop {
            let mut c = self.take().ok_or(())?;
            if c == ']' && !first {
                break;
            }
            first = false;
            let atom = if c == '\\' {
                self.class_escape()?
            } else {
                ClassAtom::Char(c)
            };
            if let ClassAtom::Char(start) = atom.clone() {
                if self.peek() == Some('-') && self.chars.get(self.pos + 1).copied() != Some(']') {
                    self.pos += 1;
                    c = self.take().ok_or(())?;
                    let end = if c == '\\' {
                        match self.class_escape()? {
                            ClassAtom::Char(end) => end,
                            _ => return Err(()),
                        }
                    } else {
                        c
                    };
                    atoms.push(ClassAtom::Range(start, end));
                } else {
                    atoms.push(atom);
                }
            } else {
                atoms.push(atom);
            }
        }
        Ok(Ast::Class { negated, atoms })
    }
}

fn compile(ast: &Ast, program: &mut Vec<Inst>, line_anchors: bool) {
    match ast {
        Ast::Empty => {}
        Ast::Literal(c) => program.push(Inst::Char(*c)),
        Ast::Any => program.push(Inst::Any),
        Ast::Class { negated, atoms } => program.push(Inst::Class {
            negated: *negated,
            atoms: atoms.clone(),
        }),
        Ast::Start => program.push(Inst::Start { line: line_anchors }),
        Ast::End => program.push(Inst::End { line: line_anchors }),
        Ast::WordBoundary => program.push(Inst::WordBoundary),
        Ast::Group(index, inner) => {
            if let Some(index) = index {
                program.push(Inst::Save(index * 2));
            }
            compile(inner, program, line_anchors);
            if let Some(index) = index {
                program.push(Inst::Save(index * 2 + 1));
            }
        }
        Ast::Concat(nodes) => {
            for node in nodes {
                compile(node, program, line_anchors);
            }
        }
        Ast::Alt(parts) => {
            let mut jumps = Vec::new();
            for (i, part) in parts.iter().enumerate() {
                if i + 1 < parts.len() {
                    let split = program.len();
                    program.push(Inst::Split(0, 0));
                    program[split] = Inst::Split(program.len(), 0);
                    compile(part, program, line_anchors);
                    let jump = program.len();
                    program.push(Inst::Jump(0));
                    jumps.push(jump);
                    let next = program.len();
                    if let Inst::Split(_, alternative) = &mut program[split] {
                        *alternative = next;
                    }
                } else {
                    compile(part, program, line_anchors);
                }
            }
            let end = program.len();
            for jump in jumps {
                program[jump] = Inst::Jump(end);
            }
        }
        Ast::Repeat(inner, min, max, greedy) => {
            compile_repeat(inner, *min, *max, *greedy, program, line_anchors)
        }
    }
}

fn compile_repeat(
    inner: &Ast,
    min: usize,
    max: Option<usize>,
    greedy: bool,
    program: &mut Vec<Inst>,
    line_anchors: bool,
) {
    for _ in 0..min {
        compile(inner, program, line_anchors);
    }
    match max {
        Some(max) => {
            let mut splits = Vec::new();
            for _ in min..max {
                let split = program.len();
                program.push(Inst::Split(0, 0));
                let body = program.len();
                program[split] = if greedy {
                    Inst::Split(body, usize::MAX)
                } else {
                    Inst::Split(usize::MAX, body)
                };
                splits.push(split);
                compile(inner, program, line_anchors);
            }
            let end = program.len();
            for split in splits {
                program[split] = match program[split] {
                    Inst::Split(body, usize::MAX) => Inst::Split(body, end),
                    Inst::Split(usize::MAX, body) => Inst::Split(end, body),
                    _ => unreachable!(),
                };
            }
        }
        None => {
            let split = program.len();
            program.push(Inst::Split(0, 0));
            let body = program.len();
            compile(inner, program, line_anchors);
            program.push(Inst::Jump(split));
            let end = program.len();
            program[split] = if greedy {
                Inst::Split(body, end)
            } else {
                Inst::Split(end, body)
            };
        }
    }
}

fn class_matches(atom: &ClassAtom, c: char) -> bool {
    match atom {
        ClassAtom::Char(want) => *want == c,
        ClassAtom::Range(start, end) => *start <= c && c <= *end,
        ClassAtom::Digit(neg) => c.is_ascii_digit() != *neg,
        ClassAtom::Space(neg) => c.is_whitespace() != *neg,
        ClassAtom::Word(neg) => (c.is_alphanumeric() || c == '_') != *neg,
    }
}

fn run(
    program: &[Inst],
    chars: &[char],
    mut pc: usize,
    mut pos: usize,
    saves: &mut [Option<usize>],
    depth: usize,
) -> Option<usize> {
    if depth > chars.len().saturating_mul(program.len()).saturating_mul(4) + 10_000 {
        return None;
    }
    loop {
        match program.get(pc)? {
            Inst::Char(c) => {
                if chars.get(pos) != Some(c) {
                    return None;
                }
                pos += 1;
                pc += 1;
            }
            Inst::Any => {
                if chars.get(pos).is_none_or(|c| *c == '\n') {
                    return None;
                }
                pos += 1;
                pc += 1;
            }
            Inst::Class { negated, atoms } => {
                let c = *chars.get(pos)?;
                let hit = atoms.iter().any(|atom| class_matches(atom, c));
                if hit == *negated {
                    return None;
                }
                pos += 1;
                pc += 1;
            }
            Inst::Start { line } => {
                let ok = pos == 0 || (*line && chars.get(pos.wrapping_sub(1)) == Some(&'\n'));
                if !ok {
                    return None;
                }
                pc += 1;
            }
            Inst::End { line } => {
                let ok = pos == chars.len() || (*line && chars.get(pos) == Some(&'\n'));
                if !ok {
                    return None;
                }
                pc += 1;
            }
            Inst::WordBoundary => {
                let before = pos
                    .checked_sub(1)
                    .and_then(|i| chars.get(i))
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_');
                let after = chars
                    .get(pos)
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_');
                if before == after {
                    return None;
                }
                pc += 1;
            }
            Inst::Save(slot) => {
                if *slot < saves.len() {
                    saves[*slot] = Some(pos);
                }
                pc += 1;
            }
            Inst::Split(first, second) => {
                let mut first_saves = saves.to_vec();
                if let Some(end) = run(program, chars, *first, pos, &mut first_saves, depth + 1) {
                    saves.copy_from_slice(&first_saves);
                    return Some(end);
                }
                pc = *second;
            }
            Inst::Jump(target) => pc = *target,
            Inst::Match => return Some(pos),
        }
    }
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Self, ()> {
        let mut parser = Parser::new(pattern);
        let multiline = parser.multiline;
        let ast = parser.parse()?;
        let mut program = vec![Inst::Save(0)];
        compile(&ast, &mut program, multiline);
        program.push(Inst::Save(1));
        program.push(Inst::Match);
        let anchored = pattern.starts_with('^');
        Ok(Self {
            program,
            capture_slots: (parser.group_count + 1) * 2,
            anchored,
        })
    }

    fn captures_spans<'h>(&self, text: &'h str) -> Option<Vec<Option<(usize, usize)>>> {
        let chars: Vec<char> = text.chars().collect();
        let mut byte_positions = Vec::with_capacity(chars.len() + 1);
        byte_positions.extend(text.char_indices().map(|(index, _)| index));
        byte_positions.push(text.len());
        let positions: Vec<usize> = if self.anchored {
            vec![0]
        } else {
            (0..=chars.len()).collect()
        };
        for start in positions {
            let mut saves = vec![None; self.capture_slots];
            if run(&self.program, &chars, 0, start, &mut saves, 0).is_some() {
                let mut spans = Vec::new();
                for pair in saves.chunks(2) {
                    spans.push(match pair {
                        [Some(a), Some(b)] => Some((byte_positions[*a], byte_positions[*b])),
                        _ => None,
                    });
                }
                return Some(spans);
            }
        }
        None
    }

    pub fn captures<'h>(&self, text: &'h str) -> Option<Captures<'h>> {
        Some(Captures {
            text,
            spans: self.captures_spans(text)?,
        })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.captures_spans(text).is_some()
    }

    pub fn replace<'h>(&self, text: &'h str, replacement: &str) -> Cow<'h, str> {
        let Some(captures) = self.captures(text) else {
            return Cow::Borrowed(text);
        };
        let Some(whole) = captures.get(0) else {
            return Cow::Borrowed(text);
        };
        let mut out = String::with_capacity(text.len() + replacement.len());
        out.push_str(&text[..whole.start()]);
        out.push_str(replacement);
        out.push_str(&text[whole.end()..]);
        Cow::Owned(out)
    }

    pub fn find_iter<'h>(&self, text: &'h str) -> impl Iterator<Item = Match<'h>> {
        let mut found = Vec::new();
        let mut offset = 0;
        while offset <= text.len() {
            let tail = &text[offset..];
            let Some(captures) = self.captures(tail) else {
                break;
            };
            let Some(whole) = captures.get(0) else { break };
            let start = offset + whole.start();
            let end = offset + whole.end();
            found.push(Match { text, start, end });
            let next = if end == start { end + 1 } else { end };
            if next > text.len() || next <= offset {
                break;
            }
            offset = next;
        }
        found.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::Regex;

    #[test]
    fn parses_agent_line() {
        let pattern =
            Regex::new(r"^(\S+) \[([^\]]+)\](?: parent=\S+ depth=\d+)?(?: — (.*))?$").unwrap();
        let captures = pattern
            .captures("agent-1 [completed] — Investigate")
            .unwrap();
        assert_eq!(captures.get(1).unwrap().as_str(), "agent-1");
        assert_eq!(captures.get(2).unwrap().as_str(), "completed");
        assert_eq!(captures.get(3).unwrap().as_str(), "Investigate");
    }

    #[test]
    fn parses_exit_suffix() {
        let pattern = Regex::new(r"\n\[exit code: (-?\d+|null)\]$").unwrap();
        let captures = pattern.captures("output\n[exit code: 17]").unwrap();
        assert_eq!(captures.get(0).unwrap().start(), 6);
        assert_eq!(captures.get(1).unwrap().as_str(), "17");
    }

    #[test]
    fn parses_multiline_number_boundaries() {
        let pattern = Regex::new(r"(?m)^\d+\. ").unwrap();
        let starts: Vec<_> = pattern
            .find_iter("one\n1. alpha\n2. beta")
            .map(|m| m.start())
            .collect();
        assert_eq!(starts, vec![4, 13]);
    }

    #[test]
    fn parses_read_envelope() {
        let pattern = Regex::new(
            r"^<path>[^\n]*</path>\n<type>file</type>\n<content>\n([\s\S]*)\n</content>$",
        )
        .unwrap();
        let captures = pattern
            .captures("<path>/a</path>\n<type>file</type>\n<content>\nhello\nworld\n</content>")
            .unwrap();
        assert_eq!(captures.get(1).unwrap().as_str(), "hello\nworld");
    }

    #[test]
    fn honors_word_boundaries() {
        let pattern = Regex::new(r"\b(\d+) rounds?\b").unwrap();
        assert_eq!(
            pattern
                .captures("after 3 rounds done")
                .unwrap()
                .get(1)
                .unwrap()
                .as_str(),
            "3"
        );
    }
}
