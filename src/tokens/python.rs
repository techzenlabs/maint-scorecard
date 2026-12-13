//! Python's tokens as `CPython` 3.14's `tokenize` module yields them, read natively.
//!
//! The clone inventory compares token words, `TYPE\0text`, and the scorecard this was ported
//! from took them from `tokenize.generate_tokens`. So the f-string pieces, the `INDENT` and
//! `DEDENT` tokens and the lines they land on follow that module, down to its quirks: a doubled
//! brace ends a middle piece after one brace, a `\N{...}` escape ends one after its name, and a
//! format specification always closes with a middle piece, if an empty one.
//!
//! It is a tokenizer, not a parser: text that tokenizes but would not parse is read, and the
//! reading is the tokens it holds.

use super::Unreadable;

/// A token's type, named as `tokenize.tok_name` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Name,
    Number,
    Str,
    Op,
    Newline,
    Indent,
    Dedent,
    Comment,
    FStart,
    FMiddle,
    FEnd,
    TStart,
    TMiddle,
    TEnd,
}

impl Kind {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Name => "NAME",
            Self::Number => "NUMBER",
            Self::Str => "STRING",
            Self::Op => "OP",
            Self::Newline => "NEWLINE",
            Self::Indent => "INDENT",
            Self::Dedent => "DEDENT",
            Self::Comment => "COMMENT",
            Self::FStart => "FSTRING_START",
            Self::FMiddle => "FSTRING_MIDDLE",
            Self::FEnd => "FSTRING_END",
            Self::TStart => "TSTRING_START",
            Self::TMiddle => "TSTRING_MIDDLE",
            Self::TEnd => "TSTRING_END",
        }
    }
}

/// One token: its type, its text, and the lines it starts and ends on, counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    pub line: u32,
    pub end_line: u32,
}

impl Token<'_> {
    /// The word the inventory compares: the type's name, a NUL, and the text, which
    /// `tokenize`'s `NEWLINE`, `INDENT` and `DEDENT` carry as whitespace and the inventory drops.
    #[must_use]
    pub fn word(&self) -> String {
        let text = match self.kind {
            Kind::Newline | Kind::Indent | Kind::Dedent => "",
            _ => self.text,
        };
        format!("{}\0{text}", self.kind.name())
    }
}

/// `text`'s tokens, comments included.
///
/// # Errors
///
/// Refuses what `tokenize` refuses: an unterminated string, unbalanced brackets, an unindent
/// that matches no outer level, and a character no token starts with.
pub fn tokens(text: &str) -> Result<Vec<Token<'_>>, Unreadable> {
    let mut lexer = Lexer {
        src: text,
        pos: 0,
        line: 1,
        tokens: Vec::new(),
        indents: Vec::new(),
        depth: 0,
        stack: Vec::new(),
        at_line_start: true,
        line_has_tokens: false,
    };
    while lexer.step()? {}
    lexer.finish()
}

const OPERATORS: [&str; 48] = [
    "**=", "...", "//=", ">>=", "<<=", "!=", "%=", "&=", "**", "*=", "+=", "-=", "->", "//", "/=",
    ":=", "<<", "<=", "==", ">=", ">>", "@=", "^=", "|=", "%", "&", "(", ")", "*", "+", ",", "-",
    ".", "/", ":", ";", "<", "=", ">", "@", "[", "]", "^", "{", "|", "}", "~", "!",
];

#[derive(Clone, Copy, Debug)]
struct Quote {
    mark: u8,
    triple: bool,
}

impl Quote {
    fn text(self) -> &'static str {
        match (self.mark, self.triple) {
            (b'"', true) => "\"\"\"",
            (b'"', false) => "\"",
            (_, true) => "'''",
            (_, false) => "'",
        }
    }
}

/// Where the lexer is inside an f-string or t-string.
#[derive(Clone, Copy, Debug)]
enum Context {
    /// The literal text, or a replacement field's format specification when `spec`.
    Text {
        quote: Quote,
        raw: bool,
        template: bool,
        spec: bool,
    },
    /// A replacement field's expression, `depth` brackets deep.
    Field { depth: usize },
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    line: u32,
    tokens: Vec<Token<'a>>,
    indents: Vec<usize>,
    /// Open brackets outside any f-string.
    depth: usize,
    stack: Vec<Context>,
    at_line_start: bool,
    line_has_tokens: bool,
}

impl<'a> Lexer<'a> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.src.as_bytes().get(self.pos + ahead).copied()
    }

    fn fail<T>(&self, what: &'static str) -> Result<T, Unreadable> {
        Err(Unreadable {
            line: self.line,
            what: what.to_owned(),
        })
    }

    fn push(&mut self, kind: Kind, start: usize, line: u32) {
        self.tokens.push(Token {
            kind,
            text: &self.src[start..self.pos],
            line,
            end_line: self.line,
        });
        if kind != Kind::Comment {
            self.line_has_tokens = true;
        }
    }

    /// One token, or one stretch of f-string text; false at the end of the text.
    fn step(&mut self) -> Result<bool, Unreadable> {
        if let Some(Context::Text {
            quote,
            raw,
            template,
            spec,
        }) = self.stack.last().copied()
        {
            self.text(quote, raw, template, spec)?;
            return Ok(true);
        }
        if self.at_line_start && self.depth == 0 && self.stack.is_empty() {
            self.indentation()?;
        }
        while matches!(self.peek(0), Some(b' ' | b'\t' | b'\x0c')) {
            self.pos += 1;
        }
        let Some(byte) = self.peek(0) else {
            return Ok(false);
        };
        match byte {
            b'#' => self.comment(),
            b'\\' => self.continuation()?,
            b'\n' => self.newline(),
            b'\r' if self.peek(1) == Some(b'\n') => {
                self.pos += 1;
                self.newline();
            }
            // A carriage return that ends the file ends its line, as in CPython. One inside a
            // line is left to `operator`, which refuses it: the original's line reader splits
            // at `\n` only, so it read such a return as part of the next token.
            b'\r' if self.peek(1).is_none() => self.newline(),
            b'0'..=b'9' => self.number()?,
            b'.' if self.peek(1).is_some_and(|b| b.is_ascii_digit()) => self.number()?,
            b'"' | b'\'' => self.string(self.pos)?,
            _ if starts_name(&self.src[self.pos..]) => self.name()?,
            _ => self.operator()?,
        }
        Ok(true)
    }

    /// Measure a logical line's indentation and emit its `INDENT` or `DEDENT` tokens. A blank or
    /// comment-only line has none.
    fn indentation(&mut self) -> Result<(), Unreadable> {
        self.at_line_start = false;
        let mut column = 0;
        let mut at = self.pos;
        loop {
            match self.src.as_bytes().get(at) {
                Some(b' ') => column += 1,
                Some(b'\t') => column = (column / 8 + 1) * 8,
                Some(b'\x0c') => column = 0,
                _ => break,
            }
            at += 1;
        }
        self.pos = at;
        if matches!(self.peek(0), None | Some(b'#' | b'\n' | b'\r')) {
            return Ok(());
        }
        let top = self.indents.last().copied().unwrap_or(0);
        if column > top {
            self.indents.push(column);
            self.push(Kind::Indent, self.pos, self.line);
            return Ok(());
        }
        while self.indents.last().is_some_and(|&level| column < level) {
            self.indents.pop();
            self.push(Kind::Dedent, self.pos, self.line);
        }
        if self.indents.last().copied().unwrap_or(0) != column {
            return self.fail("an unindent that matches no outer indentation level");
        }
        Ok(())
    }

    fn comment(&mut self) {
        let start = self.pos;
        let rest = &self.src[start..];
        self.pos += rest.find(['\n', '\r']).unwrap_or(rest.len());
        self.push(Kind::Comment, start, self.line);
    }

    fn continuation(&mut self) -> Result<(), Unreadable> {
        let skip = match (self.peek(1), self.peek(2)) {
            (Some(b'\n'), _) => 2,
            (Some(b'\r'), Some(b'\n')) => 3,
            _ => return self.fail("a backslash that continues no line"),
        };
        self.pos += skip;
        self.line += 1;
        Ok(())
    }

    /// A line break: `NEWLINE` when it ends a logical line, or a dropped `NL`.
    fn newline(&mut self) {
        let start = self.pos;
        self.pos += 1;
        let logical = self.depth == 0 && self.stack.is_empty();
        if logical && self.line_has_tokens {
            self.push(Kind::Newline, start, self.line);
            self.line_has_tokens = false;
        }
        if logical {
            self.at_line_start = true;
        }
        self.line += 1;
    }

    /// A number, ending where `CPython` 3.14's tokenizer ends it: a word right after the digits
    /// is a token of its own (`1abc` is `1` and `abc`), an `e` with no digits after it is not
    /// part of the number (`1e` is `1` and `e`), and an underscore must stand between two digits.
    fn number(&mut self) -> Result<(), Unreadable> {
        let start = self.pos;
        if self.peek(0) == Some(b'0')
            && let Some(radix) = self.peek(1).and_then(radix_of)
        {
            self.pos += 2;
            return self.radix_digits(start, radix);
        }
        self.digits(u8::is_ascii_digit, "invalid decimal literal")?;
        if self.peek(0) == Some(b'.') {
            self.pos += 1;
            if self.peek(0).is_some_and(|b| b.is_ascii_digit()) {
                self.digits(u8::is_ascii_digit, "invalid decimal literal")?;
            }
        }
        if matches!(self.peek(0), Some(b'e' | b'E')) {
            let signed = matches!(self.peek(1), Some(b'+' | b'-'));
            let first = self.peek(if signed { 2 } else { 1 });
            if first.is_some_and(|b| b.is_ascii_digit()) {
                self.pos += if signed { 2 } else { 1 };
                self.digits(u8::is_ascii_digit, "invalid decimal literal")?;
            } else if signed {
                return self.fail("invalid decimal literal");
            }
        }
        if matches!(self.peek(0), Some(b'j' | b'J')) {
            self.pos += 1;
        }
        self.push(Kind::Number, start, self.line);
        Ok(())
    }

    /// The digits after a `0x`, `0o` or `0b` prefix. A literal with no digit is refused, and
    /// so is a decimal digit the radix does not have (`0b102`), as `CPython` refuses them.
    fn radix_digits(&mut self, start: usize, radix: Radix) -> Result<(), Unreadable> {
        if self.peek(0) == Some(b'_') {
            self.pos += 1;
        }
        if !self.peek(0).is_some_and(|b| radix.has(b)) {
            return self.fail(radix.invalid());
        }
        self.digits(|b| radix.has(*b), radix.invalid())?;
        if self.peek(0).is_some_and(|b| b.is_ascii_digit()) {
            return self.fail(radix.invalid_digit());
        }
        self.push(Kind::Number, start, self.line);
        Ok(())
    }

    /// A run of digits `is_digit` accepts, single underscores allowed only between two of them.
    fn digits(
        &mut self,
        is_digit: impl Fn(&u8) -> bool,
        invalid: &'static str,
    ) -> Result<(), Unreadable> {
        while let Some(b) = self.peek(0) {
            if is_digit(&b) {
                self.pos += 1;
            } else if b == b'_' {
                if !self.peek(1).is_some_and(|next| is_digit(&next)) {
                    return self.fail(invalid);
                }
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// A name, or the prefix of a string that follows it with no space between.
    fn name(&mut self) -> Result<(), Unreadable> {
        let start = self.pos;
        let rest = &self.src[start..];
        let end = rest
            .char_indices()
            .find(|&(_, c)| !continues_name(c))
            .map_or(rest.len(), |(at, _)| at);
        let word = &rest[..end];
        let quoted = matches!(rest.as_bytes().get(end), Some(b'"' | b'\''));
        if quoted && is_prefix(word) {
            self.pos += end;
            return self.string(start);
        }
        self.pos += end;
        self.push(Kind::Name, start, self.line);
        Ok(())
    }

    /// A string whose prefix starts at `start` and whose quote is at the current position.
    fn string(&mut self, start: usize) -> Result<(), Unreadable> {
        let prefix = self.src[start..self.pos].to_ascii_lowercase();
        let mark = self.peek(0).unwrap_or(b'"');
        let triple = self.peek(1) == Some(mark) && self.peek(2) == Some(mark);
        let quote = Quote { mark, triple };
        self.pos += quote.text().len();
        let raw = prefix.contains('r');
        let template = prefix.contains('t');
        if template || prefix.contains('f') {
            let kind = if template { Kind::TStart } else { Kind::FStart };
            self.push(kind, start, self.line);
            self.stack.push(Context::Text {
                quote,
                raw,
                template,
                spec: false,
            });
            return Ok(());
        }
        let line = self.line;
        loop {
            match self.peek(0) {
                None => return self.fail("an unterminated string"),
                Some(b'\\') => self.skip_escaped(),
                Some(b'\n') if !triple => return self.fail("an unterminated string"),
                Some(b'\n') => {
                    self.pos += 1;
                    self.line += 1;
                }
                Some(_) if self.src[self.pos..].starts_with(quote.text()) => break,
                Some(_) => self.pos += char_len(&self.src[self.pos..]),
            }
        }
        self.pos += quote.text().len();
        self.push(Kind::Str, start, line);
        Ok(())
    }

    /// A backslash and the character it escapes, which may be a line break.
    fn skip_escaped(&mut self) {
        self.pos += 1;
        match self.peek(0) {
            Some(b'\n') => {
                self.pos += 1;
                self.line += 1;
            }
            Some(b'\r') if self.peek(1) == Some(b'\n') => {
                self.pos += 2;
                self.line += 1;
            }
            Some(_) => self.pos += char_len(&self.src[self.pos..]),
            None => {}
        }
    }

    fn operator(&mut self) -> Result<(), Unreadable> {
        let start = self.pos;
        let rest = &self.src[start..];
        let field = match self.stack.last() {
            Some(Context::Field { depth }) => Some(*depth),
            _ => None,
        };
        // At a replacement field's own level, `:` opens the format specification and `}`
        // closes the field, whatever follows them.
        let op = if field == Some(0) && (rest.starts_with(':') || rest.starts_with('}')) {
            &rest[..1]
        } else {
            match OPERATORS.iter().find(|op| rest.starts_with(**op)) {
                Some(op) => *op,
                None => return self.fail("a character no Python token starts with"),
            }
        };
        self.pos += op.len();
        self.push(Kind::Op, start, self.line);
        self.bracket(op, field)
    }

    /// Track the brackets `op` opens or closes, and the f-string contexts it enters or leaves.
    fn bracket(&mut self, op: &str, field: Option<usize>) -> Result<(), Unreadable> {
        match (op, field) {
            (":", Some(0)) => {
                let Some(text) = self.enclosing_text() else {
                    return self.fail("a format specification outside an f-string");
                };
                self.stack.push(text);
            }
            ("}", Some(0)) => {
                self.stack.pop();
            }
            ("(" | "[" | "{", Some(depth)) => self.set_field_depth(depth + 1),
            (")" | "]" | "}", Some(depth)) => match depth.checked_sub(1) {
                Some(depth) => self.set_field_depth(depth),
                None => return self.fail("a closing bracket with none open"),
            },
            ("(" | "[" | "{", None) => self.depth += 1,
            (")" | "]" | "}", None) => match self.depth.checked_sub(1) {
                Some(depth) => self.depth = depth,
                None => return self.fail("a closing bracket with none open"),
            },
            _ => {}
        }
        Ok(())
    }

    fn set_field_depth(&mut self, depth: usize) {
        if let Some(Context::Field { depth: at }) = self.stack.last_mut() {
            *at = depth;
        }
    }

    /// The format specification context for the field on top of the stack: the text context
    /// under it, marked as a specification.
    fn enclosing_text(&self) -> Option<Context> {
        self.stack.iter().rev().find_map(|context| match *context {
            Context::Text {
                quote,
                raw,
                template,
                ..
            } => Some(Context::Text {
                quote,
                raw,
                template,
                spec: true,
            }),
            Context::Field { .. } => None,
        })
    }

    fn finish(mut self) -> Result<Vec<Token<'a>>, Unreadable> {
        if !self.stack.is_empty() {
            return self.fail("an unterminated f-string");
        }
        if self.depth > 0 {
            return self.fail("a bracket still open at the end of the text");
        }
        if self.line_has_tokens {
            let end = self.pos;
            self.push(Kind::Newline, end, self.line);
        }
        // `tokenize` reads a final line with no line break as if it had one. A final carriage
        // return is a line break, already counted where it ended its line.
        if !self.src.is_empty() && !self.src.ends_with(['\n', '\r']) {
            self.line += 1;
        }
        while self.indents.pop().is_some() {
            let end = self.pos;
            self.push(Kind::Dedent, end, self.line);
        }
        Ok(self.tokens)
    }
}

/// The f-string half of the lexer: literal text, format specifications and their ends.
impl Lexer<'_> {
    /// One stretch of an f-string's text, up to the next token that is not text.
    fn text(
        &mut self,
        quote: Quote,
        raw: bool,
        template: bool,
        spec: bool,
    ) -> Result<(), Unreadable> {
        let (middle, end) = if template {
            (Kind::TMiddle, Kind::TEnd)
        } else {
            (Kind::FMiddle, Kind::FEnd)
        };
        let mut start = (self.pos, self.line);
        loop {
            let rest = &self.src[self.pos..];
            let Some(&byte) = rest.as_bytes().first() else {
                return self.fail("an unterminated f-string");
            };
            if !spec && rest.starts_with(quote.text()) {
                self.middle(middle, start, false);
                let at = self.pos;
                self.pos += quote.text().len();
                self.push(end, at, self.line);
                self.stack.pop();
                return Ok(());
            }
            match (byte, rest.as_bytes().get(1).copied()) {
                (b'\\', next) => {
                    if self.escape(raw, next) {
                        self.middle(middle, start, false);
                        start = (self.pos, self.line);
                    }
                }
                (b'{' | b'}', Some(next)) if !spec && next == byte => {
                    self.pos += 1;
                    self.middle(middle, start, false);
                    self.pos += 1;
                    start = (self.pos, self.line);
                }
                (b'{', _) => {
                    self.open_field(middle, start);
                    return Ok(());
                }
                (b'}', _) if spec => {
                    self.close_spec(middle, start);
                    return Ok(());
                }
                (b'}', _) => return self.fail("a single closing brace in an f-string"),
                (b'\n', _) if !quote.triple => return self.fail("an unterminated f-string"),
                (b'\n', _) => {
                    self.pos += 1;
                    self.line += 1;
                }
                _ => self.pos += char_len(rest),
            }
        }
    }

    /// Consume a backslash escape in f-string text; true when it was a `\N{...}` named escape,
    /// which ends the middle piece it is in. A backslash before a brace is text on its own.
    fn escape(&mut self, raw: bool, next: Option<u8>) -> bool {
        if !raw && next == Some(b'N') && self.peek(2) == Some(b'{') {
            let rest = &self.src[self.pos..];
            self.pos += rest.find('}').map_or(rest.len(), |at| at + 1);
            return true;
        }
        if matches!(next, Some(b'{' | b'}')) {
            self.pos += 1;
        } else {
            self.skip_escaped();
        }
        false
    }

    /// Emit the middle piece from `start` to here: always when `always`, else when not empty.
    fn middle(&mut self, kind: Kind, start: (usize, u32), always: bool) {
        if always || self.pos > start.0 {
            self.tokens.push(Token {
                kind,
                text: &self.src[start.0..self.pos],
                line: start.1,
                end_line: self.line,
            });
            self.line_has_tokens = true;
        }
    }

    fn open_field(&mut self, middle: Kind, start: (usize, u32)) {
        self.middle(middle, start, false);
        let at = self.pos;
        self.pos += 1;
        self.push(Kind::Op, at, self.line);
        self.stack.push(Context::Field { depth: 0 });
    }

    /// The `}` that ends a format specification ends its field too.
    fn close_spec(&mut self, middle: Kind, start: (usize, u32)) {
        self.middle(middle, start, true);
        let at = self.pos;
        self.pos += 1;
        self.push(Kind::Op, at, self.line);
        self.stack.pop();
        self.stack.pop();
    }
}

fn char_len(rest: &str) -> usize {
    rest.chars().next().map_or(1, char::len_utf8)
}

fn starts_name(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_alphabetic() || !c.is_ascii() && !c.is_whitespace())
}

fn continues_name(c: char) -> bool {
    c == '_' || c.is_alphanumeric() || !c.is_ascii() && !c.is_whitespace()
}

/// The base a `0x`, `0o` or `0b` prefix names.
#[derive(Clone, Copy)]
enum Radix {
    Hex,
    Octal,
    Binary,
}

impl Radix {
    fn has(self, b: u8) -> bool {
        match self {
            Self::Hex => b.is_ascii_hexdigit(),
            Self::Octal => matches!(b, b'0'..=b'7'),
            Self::Binary => matches!(b, b'0' | b'1'),
        }
    }

    fn invalid(self) -> &'static str {
        match self {
            Self::Hex => "invalid hexadecimal literal",
            Self::Octal => "invalid octal literal",
            Self::Binary => "invalid binary literal",
        }
    }

    fn invalid_digit(self) -> &'static str {
        match self {
            Self::Hex => "invalid hexadecimal literal",
            Self::Octal => "invalid digit in octal literal",
            Self::Binary => "invalid digit in binary literal",
        }
    }
}

fn radix_of(b: u8) -> Option<Radix> {
    match b {
        b'x' | b'X' => Some(Radix::Hex),
        b'o' | b'O' => Some(Radix::Octal),
        b'b' | b'B' => Some(Radix::Binary),
        _ => None,
    }
}

/// Whether `word` is a string prefix: `r`, `b`, `u`, `f` and `t`, alone or as the pairs Python
/// accepts, in any case.
fn is_prefix(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "r" | "b" | "u" | "f" | "t" | "rb" | "br" | "fr" | "rf" | "tr" | "rt"
    )
}
