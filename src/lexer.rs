//! This module divides Rattle source into tokens. The braces of a clause and the AnTT text in them
//! are one token.
//!
//! The file `compiler/syntax/specs/Lookahead.antt` of Rattle gives the rules for the start of AnTT
//! text. The file `compiler/syntax/src/antt_text.rt` gives the rules for its end.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ident,
    Lifetime,
    Literal,
    /// A string. The lexer uses it for `for "x"`.
    Quoted,
    /// A line comment or a block comment that is the documentation of an item.
    Doc,
    /// One byte of punctuation.
    Punct(u8),
    /// The braces of AnTT text, with the text between them.
    Antt,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Token {
    pub kind: Kind,
    pub start: u32,
    pub end: u32,
}

impl Token {
    pub fn range(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// The words that start a clause only if AnTT text comes after them.
pub const CONTEXTUAL_CLAUSES: [&str; 5] =
    ["always", "canceled", "panics_only_if", "spec", "total_if"];

pub fn lex(text: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        text,
        bytes: text.as_bytes(),
        at: 0,
        tokens: Vec::with_capacity(text.len() / 4),
    };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    tokens: Vec<Token>,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while self.at < self.bytes.len() {
            let start = self.at;
            let Some(kind) = self.next_kind() else {
                continue;
            };
            self.push(kind, start);
        }
    }

    fn push(&mut self, kind: Kind, start: usize) {
        self.tokens.push(Token {
            kind,
            start: start as u32,
            end: self.at as u32,
        });
    }

    fn byte(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    /// Reads the token at this position. The result is `None` after white space or a comment.
    fn next_kind(&mut self) -> Option<Kind> {
        let byte = self.byte(0);
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' => {
                self.at += 1;
                None
            }
            b'/' if self.byte(1) == b'/' => {
                let rest = &self.bytes[self.at..];
                let is_doc = rest.starts_with(b"//!")
                    || rest.starts_with(b"///") && !rest.starts_with(b"////");
                self.at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
                is_doc.then_some(Kind::Doc)
            }
            b'/' if self.byte(1) == b'*' => {
                let rest = &self.bytes[self.at..];
                let is_doc = rest.starts_with(b"/*!")
                    || rest.starts_with(b"/**")
                        && !rest.starts_with(b"/***")
                        && !rest.starts_with(b"/**/");
                self.block_comment();
                is_doc.then_some(Kind::Doc)
            }
            b'"' => {
                self.at += 1;
                self.string();
                Some(Kind::Quoted)
            }
            b'\'' => Some(self.quote()),
            b'0'..=b'9' => {
                self.number();
                Some(Kind::Literal)
            }
            b'{' if self.starts_antt() => {
                self.at += antt_len(&self.bytes[self.at..]);
                Some(Kind::Antt)
            }
            _ if is_word_byte(byte) => Some(self.word()),
            _ => {
                self.at += 1;
                Some(Kind::Punct(byte))
            }
        }
    }

    fn block_comment(&mut self) {
        let mut depth = 0usize;
        while self.at < self.bytes.len() {
            if self.byte(0) == b'/' && self.byte(1) == b'*' {
                depth += 1;
                self.at += 2;
            } else if self.byte(0) == b'*' && self.byte(1) == b'/' {
                depth -= 1;
                self.at += 2;
                if depth == 0 {
                    return;
                }
            } else {
                self.at += 1;
            }
        }
    }

    /// Reads a string from the position after its first quote.
    fn string(&mut self) {
        while self.at < self.bytes.len() {
            match self.byte(0) {
                b'\\' => self.at += 2,
                b'"' => {
                    self.at += 1;
                    return;
                }
                _ => self.at += 1,
            }
        }
        self.at = self.bytes.len();
    }

    fn raw_string(&mut self, hashes: usize) {
        self.at += hashes + 1;
        while self.at < self.bytes.len() {
            if self.byte(0) == b'"' && (1..=hashes).all(|n| self.byte(n) == b'#') {
                self.at += hashes + 1;
                return;
            }
            self.at += 1;
        }
    }

    fn quote(&mut self) -> Kind {
        let rest = &self.text[self.at + 1..];
        let mut chars = rest.chars();
        let first = chars.next().unwrap_or('\0');
        if first == '\\' {
            self.at += 3;
            while self.at < self.bytes.len() && self.byte(0) != b'\'' && self.byte(0) != b'\n' {
                self.at += 1;
            }
            self.at = (self.at + 1).min(self.bytes.len());
            return Kind::Literal;
        }
        if chars.next() == Some('\'') {
            self.at += 2 + first.len_utf8();
            return Kind::Literal;
        }
        self.at += 1;
        while is_word_byte(self.byte(0)) {
            self.at += 1;
        }
        Kind::Lifetime
    }

    fn number(&mut self) {
        loop {
            let byte = self.byte(0);
            let is_exponent = matches!(byte, b'+' | b'-')
                && matches!(self.bytes[self.at - 1], b'e' | b'E')
                && self.byte(1).is_ascii_digit()
                && !self.last_literal_is_hex();
            if is_word_byte(byte)
                || byte == b'.' && self.byte(1).is_ascii_digit() && !self.is_field()
                || is_exponent
            {
                self.at += 1;
            } else {
                return;
            }
        }
    }

    fn last_literal_is_hex(&self) -> bool {
        let start = self.bytes[..self.at]
            .iter()
            .rposition(|b| !is_word_byte(*b))
            .map_or(0, |at| at + 1);
        self.bytes[start..].starts_with(b"0x")
    }

    /// Tells if the number is the field of a tuple, for example in `x.0.1`.
    fn is_field(&self) -> bool {
        matches!(
            self.tokens.last(),
            Some(Token {
                kind: Kind::Punct(b'.'),
                ..
            })
        )
    }

    fn word(&mut self) -> Kind {
        let start = self.at;
        while is_word_byte(self.byte(0)) {
            self.at += 1;
        }
        let word = &self.bytes[start..self.at];
        let raw = matches!(word, b"r" | b"br" | b"cr");
        if raw || matches!(word, b"b" | b"c") {
            let hashes = self.bytes[self.at..]
                .iter()
                .take_while(|b| **b == b'#')
                .count();
            if raw && self.byte(hashes) == b'"' {
                self.raw_string(hashes);
                return Kind::Quoted;
            }
            if !raw && self.byte(0) == b'"' {
                self.at += 1;
                self.string();
                return Kind::Quoted;
            }
            if word == b"b" && self.byte(0) == b'\'' {
                self.quote();
                return Kind::Literal;
            }
            if word == b"r" && hashes == 1 && is_word_byte(self.byte(1)) {
                self.at += 1;
                while is_word_byte(self.byte(0)) {
                    self.at += 1;
                }
            }
        }
        Kind::Ident
    }

    /// Gives the word of the token that is `back` tokens before this position.
    fn word_back(&self, back: usize) -> &str {
        match self
            .tokens
            .len()
            .checked_sub(back)
            .and_then(|at| self.tokens.get(at))
        {
            Some(token) if token.kind == Kind::Ident => &self.text[token.range()],
            _ => "",
        }
    }

    fn kind_back(&self, back: usize) -> Option<Kind> {
        self.tokens
            .get(self.tokens.len().checked_sub(back)?)
            .map(|token| token.kind)
    }

    /// Tells if the `{` at this position starts AnTT text. The tokens before it give the result.
    fn starts_antt(&self) -> bool {
        let last = self.word_back(1);
        if matches!(last, "requires" | "ensures" | "ghost") {
            return true;
        }
        if CONTEXTUAL_CLAUSES.contains(&last) {
            return self.can_precede_clause(2);
        }
        match self.kind_back(1) {
            // `ensures* {`, `prove! {`
            Some(Kind::Punct(b'*')) => matches!(self.word_back(2), "requires" | "ensures"),
            Some(Kind::Punct(b'!')) => self.word_back(2) == "prove",
            // `ghost name: {`, and `ghost name: { .. } = {`
            Some(Kind::Punct(b':')) => self.word_back(3) == "ghost",
            Some(Kind::Punct(b'=')) => {
                self.word_back(3) == "ghost"
                    || self.kind_back(2) == Some(Kind::Antt)
                        && self.kind_back(3) == Some(Kind::Punct(b':'))
                        && self.word_back(5) == "ghost"
            }
            // `for "x86_64" {`
            Some(Kind::Quoted) => self.word_back(2) == "for",
            // `ensures sum {`, `ensures* rows {`
            Some(Kind::Ident) => {
                let before = self.word_back(2);
                matches!(before, "requires" | "ensures")
                    || CONTEXTUAL_CLAUSES.contains(&before) && self.can_precede_clause(3)
                    || self.kind_back(2) == Some(Kind::Punct(b'*'))
                        && matches!(self.word_back(3), "requires" | "ensures")
            }
            _ => false,
        }
    }

    /// Tells if a clause can come after the token that is `back` tokens before this position. Thus
    /// a struct with the name `spec` is not a clause.
    fn can_precede_clause(&self, back: usize) -> bool {
        match self.kind_back(back) {
            Some(Kind::Punct(byte)) => {
                matches!(byte, b')' | b'>' | b',' | b']' | b'|' | b'!' | b'}')
            }
            Some(Kind::Ident) => !matches!(
                self.word_back(back),
                "fn" | "struct"
                    | "enum"
                    | "union"
                    | "trait"
                    | "mod"
                    | "impl"
                    | "let"
                    | "return"
                    | "break"
                    | "in"
                    | "match"
                    | "if"
                    | "while"
                    | "else"
                    | "for"
                    | "loop"
                    | "unsafe"
            ),
            Some(_) => true,
            None => false,
        }
    }
}

/// Gives the maximum nesting depth that the syntax tree of a text can have. A bracket is one level.
/// Each token after the last comma or semicolon can also be one level, for example in `!!!a` or
/// `a + b + c`.
pub fn depth(text: &str, tokens: &[Token]) -> usize {
    // The number of tokens after the last comma or semicolon, for each open bracket.
    let mut open = vec![0usize];
    let (mut depth, mut deepest) = (0usize, 0usize);
    for (at, token) in tokens.iter().enumerate() {
        let last = open.len() - 1;
        match token.kind {
            Kind::Doc => continue,
            Kind::Punct(b'(' | b'[' | b'{') => {
                open.push(0);
                depth += 1;
            }
            Kind::Punct(byte @ (b')' | b']' | b'}')) => {
                if last > 0 {
                    depth -= open.pop().unwrap_or_default() + 1;
                }
                let next = tokens.get(at + 1).map(|it| &text[it.range()]);
                if let Some(inside) = open.last_mut().filter(|_| byte == b'}')
                    && next != Some("else")
                {
                    depth -= std::mem::take(inside);
                }
            }
            Kind::Punct(b',' | b';') => depth -= std::mem::take(&mut open[last]),
            _ => {
                open[last] += 1;
                depth += 1;
            }
        }
        deepest = deepest.max(depth);
    }
    deepest
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// Gives the length of the AnTT text at the start of `text`, with its braces. If the last brace is
/// missing, this is the length of the full text.
pub fn antt_len(text: &[u8]) -> usize {
    enum Mode {
        Gap,
        Word,
        Line,
        Block(usize),
        String,
        Escaped,
    }
    let get = |at: usize| text.get(at).copied().unwrap_or(0);
    let mut mode = Mode::Gap;
    let mut depth = 1usize;
    let mut at = 1;
    while at < text.len() {
        let (first, second) = (text[at], get(at + 1));
        match mode {
            Mode::Gap | Mode::Word => {
                if first == b'{' && second == b'-' {
                    mode = Mode::Block(0);
                    at += 2;
                    continue;
                }
                let in_gap = matches!(mode, Mode::Gap);
                if first == b'{' {
                    depth += 1;
                } else if first == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        return at + 1;
                    }
                }
                if in_gap && first == b'-' && second == b'-' {
                    mode = Mode::Line;
                } else if in_gap && first == b'b' && second == b'\'' {
                    let len = if get(at + 2) == b'\\' { 5 } else { 4 };
                    if get(at + len - 1) == b'\'' {
                        at += len;
                        mode = Mode::Word;
                        continue;
                    }
                    mode = Mode::Word;
                } else if first == b'"' {
                    mode = Mode::String;
                } else if first == 0xc2 && second == 0xab {
                    mode = Mode::Escaped;
                    at += 1;
                } else if matches!(
                    first,
                    b' ' | b'\n'
                        | b'\r'
                        | b'\t'
                        | b'('
                        | b')'
                        | b'{'
                        | b'}'
                        | b';'
                        | b','
                        | b'['
                        | b']'
                ) {
                    mode = Mode::Gap;
                } else {
                    mode = Mode::Word;
                }
            }
            Mode::Line => {
                if first == b'\n' {
                    mode = Mode::Gap;
                }
            }
            Mode::Block(outer) => {
                if first == b'{' && second == b'-' {
                    mode = Mode::Block(outer + 1);
                    at += 1;
                } else if first == b'-' && second == b'}' {
                    mode = if outer == 0 {
                        Mode::Gap
                    } else {
                        Mode::Block(outer - 1)
                    };
                    at += 1;
                }
            }
            Mode::String => match first {
                b'"' | b'\n' => mode = Mode::Gap,
                b'\\' if second != b'\n' => at += 1,
                _ => {}
            },
            Mode::Escaped => {
                if first == b'\n' {
                    mode = Mode::Gap;
                } else if first == 0xc2 && second == 0xbb {
                    mode = Mode::Gap;
                    at += 1;
                }
            }
        }
        at += 1;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_depth_counts_brackets_and_operators() {
        let deep = |text: &str| depth(text, &lex(text));
        assert_eq!(deep("(((a)))"), 4);
        assert_eq!(deep("!!!a"), 4);
        assert_eq!(deep("a; b; c, d"), 1);
        assert_eq!(deep("f(a, b) }}} ) x"), 3);
        assert_eq!(deep(&"if a {} else ".repeat(100)), 300);
        assert_eq!(deep(&"fn f() {} ".repeat(100)), 3);
    }
}
