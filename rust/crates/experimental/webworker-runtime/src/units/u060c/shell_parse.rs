//! The shell command-line grammar, a direct recursive-descent port of
//! `@yarnpkg/parsers`' `shell.pegjs`, which `parseShell` compiles.
//!
//! The oracle grammar is a PEG: ordered choice with backtracking. Every rule
//! below mirrors one grammar rule, including its greediness and ordering, so
//! the parsed tree is the same one the TypeScript interpreter walks.

/// One segment of a value argument.
#[derive(Debug, Clone, PartialEq)]
pub enum ArgumentSegment {
    Text {
        text: String,
    },
    Glob {
        pattern: String,
    },
    Shell {
        shell: ShellLine,
        quoted: bool,
    },
    Variable {
        name: String,
        default_value: Option<Vec<ValueArgument>>,
        alternative_value: Option<Vec<ValueArgument>>,
        quoted: bool,
    },
    Arithmetic {
        arithmetic: ArithmeticExpression,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ValueArgument {
    pub segments: Vec<ArgumentSegment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectType {
    /// `>`
    Truncate,
    /// `>>`
    Append,
    /// `<`
    Read,
    /// `<<<`
    HereString,
    /// `>&`
    DupOut,
    /// `<&`
    DupIn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RedirectArgument {
    pub subtype: RedirectType,
    pub fd: Option<u32>,
    pub args: Vec<ValueArgument>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Argument {
    Redirect(RedirectArgument),
    Value(ValueArgument),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnvSegment {
    pub name: String,
    /// Zero or one value arguments, as the grammar's `[] | [arg]` produces.
    pub args: Vec<ValueArgument>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommandKind {
    Command {
        args: Vec<Argument>,
        envs: Vec<EnvSegment>,
    },
    Subshell {
        subshell: ShellLine,
        args: Vec<RedirectArgument>,
    },
    Group {
        group: ShellLine,
        args: Vec<RedirectArgument>,
    },
    Envs {
        envs: Vec<EnvSegment>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandChain {
    pub kind: CommandKind,
    pub then: Option<Box<CommandChainThen>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandChainThen {
    /// `true` for `|&` (stderr merged into the pipe), `false` for `|`.
    pub merges_stderr: bool,
    pub chain: CommandChain,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandLine {
    pub chain: CommandChain,
    pub then: Option<Box<CommandLineThen>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineLink {
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandLineThen {
    pub link: LineLink,
    pub line: CommandLine,
}

/// One shell line: the entries a `;` / `&` separated line holds. The grammar
/// records the separator kind per entry, but the interpreter runs every entry
/// the same way (a backgrounded command runs to completion in place), so the
/// separator is not represented here.
pub type ShellLine = Vec<CommandLine>;

#[derive(Debug, Clone, PartialEq)]
pub enum ArithmeticExpression {
    Number(f64),
    Variable(String),
    Multiplication(Box<ArithmeticExpression>, Box<ArithmeticExpression>),
    Division(Box<ArithmeticExpression>, Box<ArithmeticExpression>),
    Addition(Box<ArithmeticExpression>, Box<ArithmeticExpression>),
    Subtraction(Box<ArithmeticExpression>, Box<ArithmeticExpression>),
}

/// Failure of the parse; the interpreter reports it as `bash: syntax error`.
#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ParseError {}

/// The oracle's `GLOB_PATTERN`: `/[*?]|\[[^\]]*\]/`.
pub fn is_glob_pattern(word: &str) -> bool {
    if word.contains('*') || word.contains('?') {
        return true;
    }
    let chars: Vec<char> = word.chars().collect();
    for index in 0..chars.len() {
        if chars[index] == '[' {
            let mut cursor = index + 1;
            while cursor < chars.len() && chars[cursor] != ']' {
                cursor += 1;
            }
            if cursor < chars.len() && cursor > index + 1 {
                return true;
            }
        }
    }
    false
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn expect_char(&mut self, c: char) -> Result<(), ParseError> {
        if self.peek() == Some(c) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(format!("expected '{c}'")))
        }
    }

    fn error(&self, detail: impl Into<String>) -> ParseError {
        ParseError {
            message: format!("{} near offset {}", detail.into(), self.pos),
        }
    }

    /// `S*` — the grammar's whitespace.
    fn s_star(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(index, c)| self.peek_at(index) == Some(c))
    }

    // --- top level -----------------------------------------------------------

    /// `ShellLine` — entries separated by `;` / `&`, with an optional trailing
    /// separator. Returns `None` when no command line starts here.
    fn parse_shell_line(&mut self) -> Result<Option<ShellLine>, ParseError> {
        let mut entries: ShellLine = Vec::new();
        loop {
            let save = self.pos;
            let Some(command) = self.parse_command_line()? else {
                self.pos = save;
                break;
            };
            entries.push(command);
            self.s_star();
            match self.peek() {
                Some(';') => {
                    self.pos += 1;
                    self.s_star();
                }
                Some('&') if self.peek_at(1) != Some('&') => {
                    self.pos += 1;
                    self.s_star();
                }
                _ => break,
            }
        }
        if entries.is_empty() {
            Ok(None)
        } else {
            Ok(Some(entries))
        }
    }

    /// `CommandLine` — one chain plus its right-nested `&&` / `||` continuation,
    /// exactly as the grammar nests it.
    fn parse_command_line(&mut self) -> Result<Option<CommandLine>, ParseError> {
        let save = self.pos;
        let Some(chain) = self.parse_command_chain()? else {
            self.pos = save;
            return Ok(None);
        };
        let mut line = CommandLine { chain, then: None };
        let save = self.pos;
        self.s_star();
        let link = if self.starts_with("&&") {
            self.pos += 2;
            Some(LineLink::And)
        } else if self.starts_with("||") {
            self.pos += 2;
            Some(LineLink::Or)
        } else {
            None
        };
        if let Some(link) = link {
            self.s_star();
            match self.parse_command_line()? {
                Some(rest) => {
                    line.then = Some(Box::new(CommandLineThen { link, line: rest }));
                }
                None => return Err(self.error("expected a command line")),
            }
        } else {
            self.pos = save;
        }
        Ok(Some(line))
    }

    /// `CommandChain` — one command plus its right-nested `|` / `|&` continuation.
    fn parse_command_chain(&mut self) -> Result<Option<CommandChain>, ParseError> {
        let save = self.pos;
        let Some(kind) = self.parse_command()? else {
            self.pos = save;
            return Ok(None);
        };
        let mut chain = CommandChain { kind, then: None };
        let save = self.pos;
        self.s_star();
        if self.peek() == Some('|') && self.peek_at(1) != Some('|') {
            let merges_stderr = self.peek_at(1) == Some('&');
            self.pos += if merges_stderr { 2 } else { 1 };
            self.s_star();
            match self.parse_command_chain()? {
                Some(rest) => {
                    chain.then = Some(Box::new(CommandChainThen {
                        merges_stderr,
                        chain: rest,
                    }));
                }
                None => return Err(self.error("expected a command")),
            }
        } else {
            self.pos = save;
        }
        Ok(Some(chain))
    }

    // --- commands ------------------------------------------------------------

    fn parse_command(&mut self) -> Result<Option<CommandKind>, ParseError> {
        let save = self.pos;
        self.s_star();
        if self.peek() == Some('(') {
            self.pos += 1;
            self.s_star();
            let subshell = self.parse_shell_line()?.unwrap_or_default();
            self.s_star();
            self.expect_char(')')?;
            self.s_star();
            let mut args = Vec::new();
            while let Some(redirection) = self.try_parse_redirect()? {
                args.push(redirection);
                self.s_star();
            }
            self.s_star();
            return Ok(Some(CommandKind::Subshell { subshell, args }));
        }
        if self.peek() == Some('{') {
            self.pos += 1;
            self.s_star();
            let group = self.parse_shell_line()?.unwrap_or_default();
            self.s_star();
            self.expect_char('}')?;
            self.s_star();
            let mut args = Vec::new();
            while let Some(redirection) = self.try_parse_redirect()? {
                args.push(redirection);
                self.s_star();
            }
            self.s_star();
            return Ok(Some(CommandKind::Group { group, args }));
        }
        self.pos = save;
        // envs:VariableAssignment* args:Argument+ — or envs alone.
        let mut envs = Vec::new();
        loop {
            let save = self.pos;
            self.s_star();
            match self.try_parse_variable_assignment()? {
                Some(assignment) => envs.push(assignment),
                None => {
                    self.pos = save;
                    break;
                }
            }
        }
        let mut args: Vec<Argument> = Vec::new();
        loop {
            let save = self.pos;
            self.s_star();
            if let Some(redirection) = self.try_parse_redirect()? {
                args.push(Argument::Redirect(redirection));
                continue;
            }
            match self.try_parse_strict_value_argument()? {
                Some(value) => {
                    args.push(Argument::Value(value));
                }
                None => {
                    self.pos = save;
                    break;
                }
            }
        }
        self.s_star();
        if !args.is_empty() {
            Ok(Some(CommandKind::Command { args, envs }))
        } else if !envs.is_empty() {
            Ok(Some(CommandKind::Envs { envs }))
        } else {
            self.pos = save;
            Ok(None)
        }
    }

    /// `VariableAssignment` — `NAME=value` or `NAME=`.
    fn try_parse_variable_assignment(&mut self) -> Result<Option<EnvSegment>, ParseError> {
        let save = self.pos;
        let Some(name) = self.parse_env_variable() else {
            self.pos = save;
            return Ok(None);
        };
        if self.peek() != Some('=') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        let args = match self.try_parse_strict_value_argument()? {
            Some(arg) => vec![arg],
            None => vec![],
        };
        self.s_star();
        Ok(Some(EnvSegment { name, args }))
    }

    /// `EnvVariable` — `[a-zA-Z0-9_]+`.
    fn parse_env_variable(&mut self) -> Option<String> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
            self.pos += 1;
        }
        if self.pos == start {
            None
        } else {
            Some(self.chars[start..self.pos].iter().collect())
        }
    }

    // --- redirections --------------------------------------------------------

    /// `RedirectArgument` — optional fd digit, operator, one value argument.
    fn try_parse_redirect(&mut self) -> Result<Option<RedirectArgument>, ParseError> {
        let save = self.pos;
        let mut cursor = self.pos;
        let fd = match self.chars.get(cursor) {
            Some(c) if c.is_ascii_digit() => {
                cursor += 1;
                Some(c.to_digit(10).unwrap_or(0))
            }
            _ => None,
        };
        let rest: String = self.chars[cursor..].iter().take(3).collect();
        // Ordered exactly as the grammar's RedirectType alternatives:
        // '>>' / '>&' / '>' / '<<<' / '<&' / '<'. PEG order matters little here
        // because the longest operators are prefixes of nothing else ambiguous.
        let (subtype, len) = if rest.starts_with(">>") {
            (RedirectType::Append, 2)
        } else if rest.starts_with(">&") {
            (RedirectType::DupOut, 2)
        } else if rest.starts_with('>') {
            (RedirectType::Truncate, 1)
        } else if rest.starts_with("<<<") {
            (RedirectType::HereString, 3)
        } else if rest.starts_with("<&") {
            (RedirectType::DupIn, 2)
        } else if rest.starts_with('<') {
            (RedirectType::Read, 1)
        } else {
            self.pos = save;
            return Ok(None);
        };
        self.pos = cursor + len;
        match self.try_parse_value_argument()? {
            Some(arg) => Ok(Some(RedirectArgument {
                subtype,
                fd,
                args: vec![arg],
            })),
            None => Err(self.error("expected a redirection target")),
        }
    }

    /// `ValueArgument` — `S*` then a strict argument.
    fn try_parse_value_argument(&mut self) -> Result<Option<ValueArgument>, ParseError> {
        self.s_star();
        self.try_parse_strict_value_argument()
    }

    /// `StrictValueArgument` — one or more concatenated segments.
    fn try_parse_strict_value_argument(&mut self) -> Result<Option<ValueArgument>, ParseError> {
        let mut segments: Vec<ArgumentSegment> = Vec::new();
        loop {
            let save = self.pos;
            match self.parse_argument_segment()? {
                Some(mut part) if !part.is_empty() => {
                    segments.append(&mut part);
                }
                _ => {
                    self.pos = save;
                    break;
                }
            }
        }
        if segments.is_empty() {
            Ok(None)
        } else {
            Ok(Some(ValueArgument { segments }))
        }
    }

    /// `ArgumentSegment` — the four string forms in grammar order.
    fn parse_argument_segment(&mut self) -> Result<Option<Vec<ArgumentSegment>>, ParseError> {
        if self.starts_with("$'") {
            self.pos += 2;
            let text = self.parse_cquote_text()?;
            self.expect_char('\'')?;
            return Ok(Some(vec![ArgumentSegment::Text { text }]));
        }
        if self.peek() == Some('\'') {
            self.pos += 1;
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c == '\'' {
                    break;
                }
                self.pos += 1;
            }
            let text: String = self.chars[start..self.pos].iter().collect();
            self.expect_char('\'')?;
            return Ok(Some(vec![ArgumentSegment::Text { text }]));
        }
        if self.peek() == Some('"') {
            return self.parse_dbl_quote().map(Some);
        }
        self.parse_plain_string()
    }

    /// `CQuoteStringText` — ANSI-C escapes.
    fn parse_cquote_text(&mut self) -> Result<String, ParseError> {
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated $' string")),
                Some('\'') => return Ok(out),
                Some('\\') => {
                    self.pos += 1;
                    let c = self
                        .bump()
                        .ok_or_else(|| self.error("unterminated escape"))?;
                    match c {
                        'a' => out.push('\x07'),
                        'b' => out.push('\x08'),
                        'E' | 'e' => out.push('\x1b'),
                        'f' => out.push('\x0c'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'v' => out.push('\x0b'),
                        '\\' | '\'' | '"' | '?' => out.push(c),
                        'x' => {
                            let mut digits = String::new();
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(c) if c.is_ascii_hexdigit() => {
                                        digits.push(c);
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            if digits.is_empty() {
                                out.push('x');
                            } else {
                                let value = u32::from_str_radix(&digits, 16).unwrap_or(0);
                                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                            }
                        }
                        'u' => {
                            let mut digits = String::new();
                            for _ in 0..4 {
                                match self.peek() {
                                    Some(c) if c.is_ascii_hexdigit() => {
                                        digits.push(c);
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            if digits.len() == 4 {
                                let value = u32::from_str_radix(&digits, 16).unwrap_or(0);
                                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                            } else {
                                out.push('u');
                                out.push_str(&digits);
                            }
                        }
                        'U' => {
                            let mut digits = String::new();
                            for _ in 0..8 {
                                match self.peek() {
                                    Some(c) if c.is_ascii_hexdigit() => {
                                        digits.push(c);
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            if digits.len() == 8 {
                                let value = u32::from_str_radix(&digits, 16).unwrap_or(0);
                                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                            } else {
                                out.push('U');
                                out.push_str(&digits);
                            }
                        }
                        c if c.is_digit(8) => {
                            let value = c.to_digit(8).unwrap_or(0);
                            out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                        }
                        other => out.push(other),
                    }
                }
                Some(_) => {
                    out.push(self.bump().unwrap_or('\0'));
                }
            }
        }
    }

    /// `DblQuoteString` — segments with `quoted: true`.
    fn parse_dbl_quote(&mut self) -> Result<Vec<ArgumentSegment>, ParseError> {
        debug_assert_eq!(self.peek(), Some('"'));
        if self.starts_with("\"\"") {
            self.pos += 2;
            return Ok(vec![ArgumentSegment::Text {
                text: String::new(),
            }]);
        }
        self.pos += 1;
        let mut segments: Vec<ArgumentSegment> = Vec::new();
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated string")),
                Some('"') => {
                    self.pos += 1;
                    return Ok(segments);
                }
                Some('$') => {
                    if self.starts_with("$((") {
                        let arithmetic = self.parse_arithmetic()?;
                        segments.push(ArgumentSegment::Arithmetic { arithmetic });
                        continue;
                    }
                    if self.starts_with("$(") {
                        let shell = self.parse_subshell()?;
                        segments.push(ArgumentSegment::Shell {
                            shell,
                            quoted: true,
                        });
                        continue;
                    }
                    if let Some((name, default_value, alternative_value)) =
                        self.try_parse_variable()?
                    {
                        segments.push(ArgumentSegment::Variable {
                            name,
                            default_value,
                            alternative_value,
                            quoted: true,
                        });
                        continue;
                    }
                    // A `$` forming nothing is literal text inside quotes.
                    self.pos += 1;
                    segments.push(ArgumentSegment::Text {
                        text: "$".to_string(),
                    });
                }
                Some('\\') => {
                    if self.peek_at(1) == Some('\n') {
                        self.pos += 2;
                        continue;
                    }
                    if matches!(self.peek_at(1), Some('\\' | '$' | '"' | '`')) {
                        self.pos += 1;
                        let c = self.bump().unwrap_or('\\');
                        segments.push(ArgumentSegment::Text {
                            text: c.to_string(),
                        });
                        continue;
                    }
                    self.pos += 1;
                    segments.push(ArgumentSegment::Text {
                        text: "\\".to_string(),
                    });
                }
                Some(_) => {
                    let start = self.pos;
                    let mut text = String::new();
                    while let Some(c) = self.peek() {
                        if c == '$' || c == '"' || c == '\\' {
                            break;
                        }
                        text.push(c);
                        self.pos += 1;
                    }
                    if self.pos == start {
                        return Err(self.error("string text made no progress"));
                    }
                    segments.push(ArgumentSegment::Text { text });
                }
            }
        }
    }

    /// `PlainString` — one or more plain segments in grammar order:
    /// arithmetic, subshell, variable, glob, text.
    fn parse_plain_string(&mut self) -> Result<Option<Vec<ArgumentSegment>>, ParseError> {
        let mut segments: Vec<ArgumentSegment> = Vec::new();
        loop {
            if self.starts_with("$((") {
                let arithmetic = self.parse_arithmetic()?;
                segments.push(ArgumentSegment::Arithmetic { arithmetic });
                continue;
            }
            if self.starts_with("$(") {
                let shell = self.parse_subshell()?;
                segments.push(ArgumentSegment::Shell {
                    shell,
                    quoted: false,
                });
                continue;
            }
            if self.peek() == Some('$') {
                if let Some((name, default_value, alternative_value)) = self.try_parse_variable()? {
                    segments.push(ArgumentSegment::Variable {
                        name,
                        default_value,
                        alternative_value,
                        quoted: false,
                    });
                    continue;
                }
                // A `$` forming no variable cannot be plain text either (the
                // text rule excludes it); the string ends here.
                break;
            }
            // Glob trial: the maximal GlobText run, kept only when it is a pattern.
            let glob_start = self.pos;
            while let Some(c) = self.peek() {
                if matches!(c, '<' | '>' | '&' | ';' | ' ' | '\t' | '"' | '\'') {
                    break;
                }
                self.pos += 1;
            }
            if self.pos > glob_start {
                let candidate: String = self.chars[glob_start..self.pos].iter().collect();
                if is_glob_pattern(&candidate) {
                    segments.push(ArgumentSegment::Glob { pattern: candidate });
                    continue;
                }
                self.pos = glob_start;
            }
            // Plain text: `\c` escapes, the literal `{}`, or non-special chars.
            let text_start = self.pos;
            let mut text = String::new();
            loop {
                match self.peek() {
                    Some('\\') => {
                        self.pos += 1;
                        match self.bump() {
                            Some(c) => text.push(c),
                            None => text.push('\\'),
                        }
                    }
                    Some('{') if self.peek_at(1) == Some('}') => {
                        text.push_str("{}");
                        self.pos += 2;
                    }
                    Some(c)
                        if !matches!(
                            c,
                            '(' | ')'
                                | '}'
                                | '<'
                                | '>'
                                | '$'
                                | '|'
                                | '&'
                                | ';'
                                | ' '
                                | '\t'
                                | '"'
                                | '\''
                        ) =>
                    {
                        text.push(c);
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            if self.pos == text_start {
                break;
            }
            segments.push(ArgumentSegment::Text { text });
        }
        if segments.is_empty() {
            Ok(None)
        } else {
            Ok(Some(segments))
        }
    }

    // --- nested constructs ---------------------------------------------------

    /// `Subshell` — `$(` line `)`.
    fn parse_subshell(&mut self) -> Result<ShellLine, ParseError> {
        debug_assert!(self.starts_with("$("));
        self.pos += 2;
        let line = self.parse_shell_line()?.unwrap_or_default();
        self.expect_char(')')?;
        Ok(line)
    }

    /// `Variable` — `${name}` with `:-` / `:+` forms, or `$name`.
    #[allow(clippy::type_complexity)]
    fn try_parse_variable(
        &mut self,
    ) -> Result<
        Option<(
            String,
            Option<Vec<ValueArgument>>,
            Option<Vec<ValueArgument>>,
        )>,
        ParseError,
    > {
        let save = self.pos;
        if self.peek() != Some('$') {
            return Ok(None);
        }
        if self.peek_at(1) == Some('{') {
            self.pos += 2;
            let Some(name) = self.parse_identifier() else {
                self.pos = save;
                return Ok(None);
            };
            if self.starts_with(":-") {
                self.pos += 2;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Ok(Some((name, Some(vec![]), None)));
                }
                let args = self.parse_command_string()?;
                self.expect_char('}')?;
                return Ok(Some((name, Some(args), None)));
            }
            if self.starts_with(":+") {
                self.pos += 2;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Ok(Some((name, None, Some(vec![]))));
                }
                let args = self.parse_command_string()?;
                self.expect_char('}')?;
                return Ok(Some((name, None, Some(args))));
            }
            if self.peek() == Some('}') {
                self.pos += 1;
                return Ok(Some((name, None, None)));
            }
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        match self.parse_identifier() {
            Some(name) => Ok(Some((name, None, None))),
            None => {
                self.pos = save;
                Ok(None)
            }
        }
    }

    /// `Identifier` — `[$@*?#a-zA-Z0-9_-]+`.
    fn parse_identifier(&mut self) -> Option<String> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c == '$' || c == '@' || c == '*' || c == '?' || c == '#' || c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            self.pos += 1;
        }
        if self.pos == start {
            None
        } else {
            Some(self.chars[start..self.pos].iter().collect())
        }
    }

    /// `CommandString` — one or more value arguments inside `${x:-…}`.
    fn parse_command_string(&mut self) -> Result<Vec<ValueArgument>, ParseError> {
        let mut args = Vec::new();
        loop {
            let save = self.pos;
            match self.try_parse_value_argument()? {
                Some(arg) => args.push(arg),
                None => {
                    self.pos = save;
                    break;
                }
            }
        }
        if args.is_empty() {
            Err(self.error("expected a command string"))
        } else {
            self.s_star();
            Ok(args)
        }
    }

    // --- arithmetic ----------------------------------------------------------

    /// `Arithmetic` — `$((` expression `))`.
    fn parse_arithmetic(&mut self) -> Result<ArithmeticExpression, ParseError> {
        debug_assert!(self.starts_with("$(("));
        self.pos += 3;
        self.s_star();
        let value = self.parse_arithmetic_expression()?;
        self.s_star();
        if !self.starts_with("))") {
            return Err(self.error("expected '))'"));
        }
        self.pos += 2;
        Ok(value)
    }

    fn parse_arithmetic_expression(&mut self) -> Result<ArithmeticExpression, ParseError> {
        let mut left = self.parse_arithmetic_times()?;
        loop {
            let save = self.pos;
            self.s_star();
            let addition = match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    true
                }
                Some('-') => {
                    self.pos += 1;
                    false
                }
                _ => {
                    self.pos = save;
                    break;
                }
            };
            self.s_star();
            let right = self.parse_arithmetic_times()?;
            left = if addition {
                ArithmeticExpression::Addition(Box::new(left), Box::new(right))
            } else {
                ArithmeticExpression::Subtraction(Box::new(left), Box::new(right))
            };
        }
        Ok(left)
    }

    fn parse_arithmetic_times(&mut self) -> Result<ArithmeticExpression, ParseError> {
        let mut left = self.parse_arithmetic_primary()?;
        loop {
            let save = self.pos;
            self.s_star();
            let multiplication = match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    true
                }
                Some('/') => {
                    self.pos += 1;
                    false
                }
                _ => {
                    self.pos = save;
                    break;
                }
            };
            self.s_star();
            let right = self.parse_arithmetic_primary()?;
            left = if multiplication {
                ArithmeticExpression::Multiplication(Box::new(left), Box::new(right))
            } else {
                ArithmeticExpression::Division(Box::new(left), Box::new(right))
            };
        }
        Ok(left)
    }

    fn parse_arithmetic_primary(&mut self) -> Result<ArithmeticExpression, ParseError> {
        // A sign belongs to a number only: in the PEG, `sign? [0-9]+` backtracks
        // the sign when no digit follows it.
        let mut sign = 1.0_f64;
        let save = self.pos;
        if matches!(self.peek(), Some('-' | '+')) {
            let negative = self.peek() == Some('-');
            if matches!(self.peek_at(1), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
                if negative {
                    sign = -1.0;
                }
            }
        }
        if matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            let start = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
            let integer: String = self.chars[start..self.pos].iter().collect();
            if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if c.is_ascii_digit())
            {
                self.pos += 1;
                let fraction_start = self.pos;
                while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    self.pos += 1;
                }
                let fraction: String = self.chars[fraction_start..self.pos].iter().collect();
                let value: f64 = format!("{integer}.{fraction}").parse().unwrap_or(0.0);
                return Ok(ArithmeticExpression::Number(sign * value));
            }
            let value: f64 = integer.parse().unwrap_or(0.0);
            return Ok(ArithmeticExpression::Number(sign * value));
        }
        self.pos = save;
        if self.peek() == Some('$') {
            let before = self.pos;
            match self.try_parse_variable() {
                Ok(Some((name, _, _))) => return Ok(ArithmeticExpression::Variable(name)),
                _ => {
                    self.pos = before;
                }
            }
        }
        if self.peek() == Some('(') {
            self.pos += 1;
            self.s_star();
            let value = self.parse_arithmetic_expression()?;
            self.s_star();
            self.expect_char(')')?;
            return Ok(value);
        }
        if let Some(name) = self.parse_identifier() {
            return Ok(ArithmeticExpression::Variable(name));
        }
        Err(self.error("expected an arithmetic primary"))
    }
}

/// Parse one shell command line exactly as `parseShell(source, { isGlobPattern })` does.
pub fn parse_shell(source: &str) -> Result<ShellLine, ParseError> {
    let mut parser = Parser::new(source);
    parser.s_star();
    let line = parser.parse_shell_line()?.unwrap_or_default();
    parser.s_star();
    if parser.pos != parser.chars.len() {
        return Err(parser.error("unexpected input"));
    }
    Ok(line)
}
