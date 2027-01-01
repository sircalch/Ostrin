mod token;

use std::sync::atomic::{AtomicBool, Ordering};

pub use token::keyword_from_str;
pub use token::{Token, TokenKind};

/// Set by the native backends (`--emit-c`, `--compile`) before any source is lexed. Ostrin accepts identifiers that the
/// generated C reserves (for example `double` or `int`), so those identifiers are escaped while the native output is built.
static C_IDENTIFIER_ESCAPE: AtomicBool = AtomicBool::new(false);

/// C keywords (C11 and common GNU extensions) that Ostrin programs may use as identifiers. No Ostrin builtin has one of
/// these names, so escaping them never changes a builtin call.
const C_RESERVED: &[&str] = &[
    "auto",
    "bool",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "false",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "true",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "asm",
    "typeof",
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
];

/// Enables or disables the C identifier escape for the rest of the process.
pub fn set_c_identifier_escape(enabled: bool) {
    C_IDENTIFIER_ESCAPE.store(enabled, Ordering::SeqCst);
}

/// The C name of an identifier. With the escape enabled, a C-reserved name or a name that already starts with `K_` gets the
/// prefix `K_`. The map is injective: prefixed names never collide with names that are kept as they are.
pub fn c_identifier(text: String) -> String {
    if C_IDENTIFIER_ESCAPE.load(Ordering::SeqCst)
        && (C_RESERVED.contains(&text.as_str()) || text.starts_with("K_"))
    {
        format!("K_{text}")
    } else {
        text
    }
}

#[derive(Debug, Clone)]
pub struct LexError {
    pub message: String,
    pub line: usize,
    pub col: usize,
}

pub struct Lexer<'a> {
    _source: &'a str,
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
    last_token_start: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str) -> Self {
        Lexer {
            _source: source,
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            last_token_start: 0,
        }
    }

    pub fn tokenize(mut self) -> Result<Vec<Token>, LexError> {
        let mut tokens = Vec::new();
        loop {
            let newline_before = self.skip_whitespace_and_comments();
            let (line, col) = (self.line, self.col);
            let Some(c) = self.peek() else {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    lexeme: String::new(),
                    line,
                    col,
                    newline_before,
                });
                break;
            };

            self.lex_token(c, newline_before, &mut tokens)?;
        }
        Ok(tokens)
    }

    /// Lexes what starts at `c`: one token, or the several an interpolated string expands to.
    fn lex_token(
        &mut self,
        c: char,
        newline_before: bool,
        tokens: &mut Vec<Token>,
    ) -> Result<(), LexError> {
        let (line, col) = (self.line, self.col);
        let kind = if c.is_ascii_digit() {
            self.lex_number()?
        } else if c == '"' {
            return self.lex_string(newline_before, tokens);
        } else if c == '\'' {
            self.lex_char()?
        } else if is_ident_start(c) {
            self.lex_ident_or_keyword()
        } else {
            self.lex_operator_or_punct()?
        };

        let lexeme: String = self.chars[self.token_start(line, col)..self.pos]
            .iter()
            .collect();
        tokens.push(Token {
            kind,
            lexeme,
            line,
            col,
            newline_before,
        });
        Ok(())
    }

    fn token_start(&self, _line: usize, _col: usize) -> usize {
        self.last_token_start
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn skip_whitespace_and_comments(&mut self) -> bool {
        let mut saw_newline = false;
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    if c == '\n' {
                        saw_newline = true;
                    }
                    self.advance();
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.advance();
                    }
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    self.advance();
                    self.advance();
                    loop {
                        match self.peek() {
                            None => break,
                            Some('*') if self.peek_at(1) == Some('/') => {
                                self.advance();
                                self.advance();
                                break;
                            }
                            Some('\n') => {
                                saw_newline = true;
                                self.advance();
                            }
                            _ => {
                                self.advance();
                            }
                        }
                    }
                }
                _ => break,
            }
        }
        saw_newline
    }

    fn lex_number(&mut self) -> Result<TokenKind, LexError> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '_') {
            self.advance();
        }
        let mut is_float = false;
        if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if c.is_ascii_digit()) {
            is_float = true;
            self.advance();
            while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '_') {
                self.advance();
            }
        }
        // Scientific notation: `6.022e23`, `1e-9`, `2.5E+3` are Float literals.
        if matches!(self.peek(), Some('e') | Some('E')) {
            let digit_at = if matches!(self.peek_at(1), Some('+') | Some('-')) {
                2
            } else {
                1
            };
            if matches!(self.peek_at(digit_at), Some(c) if c.is_ascii_digit()) {
                is_float = true;
                for _ in 0..digit_at {
                    self.advance();
                }
                while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '_') {
                    self.advance();
                }
            }
        }
        self.last_token_start = start;
        let text: String = self.chars[start..self.pos]
            .iter()
            .filter(|c| **c != '_')
            .collect();
        // `2.5f32` / `1f32` (single precision) and `2.5f64` / `1f64` (the default width).
        if self.peek() == Some('f') {
            let mut suffix = String::new();
            let mut lookahead = 0;
            while let Some(c) = self.peek_at(lookahead) {
                if c.is_ascii_alphanumeric() {
                    suffix.push(c);
                    lookahead += 1;
                } else {
                    break;
                }
            }
            if suffix == "f32" || suffix == "f64" {
                for _ in 0..lookahead {
                    self.advance();
                }
                self.last_token_start = start;
                return if suffix == "f32" {
                    Ok(TokenKind::Float32Literal(
                        text.parse()
                            .map_err(|_| self.error("invalid float literal"))?,
                    ))
                } else {
                    Ok(TokenKind::FloatLiteral(
                        text.parse()
                            .map_err(|_| self.error("invalid float literal"))?,
                    ))
                };
            }
        }
        if is_float {
            let value: f64 = text
                .parse()
                .map_err(|_| self.error("invalid float literal"))?;
            Ok(TokenKind::FloatLiteral(value))
        } else {
            // A width suffix (`200u8`, `5i32`) directly after the digits.
            if matches!(self.peek(), Some('i') | Some('u')) {
                let mut lookahead = 0;
                let mut suffix = String::new();
                while let Some(c) = self.peek_at(lookahead) {
                    if c.is_ascii_alphanumeric() {
                        suffix.push(c);
                        lookahead += 1;
                    } else {
                        break;
                    }
                }
                if suffix == "i64" {
                    for _ in 0..lookahead {
                        self.advance();
                    }
                    self.last_token_start = start;
                    let value: i64 = text
                        .parse()
                        .map_err(|_| self.error("invalid integer literal"))?;
                    return Ok(TokenKind::IntLiteral(value));
                }
                if let Some(kind) = crate::ast::IntKind::from_suffix(&suffix) {
                    for _ in 0..lookahead {
                        self.advance();
                    }
                    self.last_token_start = start;
                    let value: i128 = text
                        .parse()
                        .map_err(|_| self.error("invalid integer literal"))?;
                    return Ok(TokenKind::SizedIntLiteral(value, kind));
                }
            }
            // A plain literal beyond `Int`'s range that still fits 64 unsigned bits is a `UInt64`.
            match text.parse::<i64>() {
                Ok(value) => Ok(TokenKind::IntLiteral(value)),
                Err(_) => {
                    let value: u64 = text
                        .parse()
                        .map_err(|_| self.error("invalid integer literal"))?;
                    Ok(TokenKind::SizedIntLiteral(
                        value as i128,
                        crate::ast::IntKind::U64,
                    ))
                }
            }
        }
    }

    /// A string without `${` is one token. `"a ${x} b"` becomes the tokens of
    /// `("a " + (x).to_string() + " b")`, so later stages need no special case.
    fn lex_string(
        &mut self,
        newline_before: bool,
        tokens: &mut Vec<Token>,
    ) -> Result<(), LexError> {
        let start = self.pos;
        let (line, col) = (self.line, self.col);
        let first = tokens.len();
        self.advance();
        let mut value = String::new();
        let mut interpolated = false;
        let mut piece_at = (start, line, col);
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated string literal")),
                Some('"') => {
                    self.advance();
                    break;
                }
                Some('\\') => {
                    self.advance();
                    value.push(self.lex_escape()?);
                }
                Some('$') if self.peek_at(1) == Some('{') => {
                    let (at_line, at_col) = (self.line, self.col);
                    let synthetic = |kind, lexeme: &str| Token {
                        kind,
                        lexeme: lexeme.to_string(),
                        line: at_line,
                        col: at_col,
                        newline_before: false,
                    };
                    if !interpolated {
                        interpolated = true;
                        tokens.push(Token {
                            newline_before,
                            line,
                            col,
                            ..synthetic(TokenKind::LParen, "(")
                        });
                    }
                    let text = self.chars[piece_at.0..self.pos].iter().collect();
                    tokens.push(Token {
                        kind: TokenKind::StringLiteral(std::mem::take(&mut value)),
                        lexeme: text,
                        line: piece_at.1,
                        col: piece_at.2,
                        newline_before: false,
                    });
                    tokens.push(synthetic(TokenKind::Plus, "+"));
                    tokens.push(synthetic(TokenKind::LParen, "("));
                    self.advance();
                    self.advance();
                    self.lex_interpolation(tokens)?;
                    for (kind, lexeme) in [
                        (TokenKind::RParen, ")"),
                        (TokenKind::Dot, "."),
                        (TokenKind::Ident("to_string".to_string()), "to_string"),
                        (TokenKind::LParen, "("),
                        (TokenKind::RParen, ")"),
                        (TokenKind::Plus, "+"),
                    ] {
                        tokens.push(synthetic(kind, lexeme));
                    }
                    piece_at = (self.pos, self.line, self.col);
                }
                Some(c) => {
                    value.push(c);
                    self.advance();
                }
            }
        }
        self.last_token_start = start;
        tokens.push(Token {
            kind: TokenKind::StringLiteral(value),
            lexeme: self.chars[piece_at.0..self.pos].iter().collect(),
            line: piece_at.1,
            col: piece_at.2,
            newline_before: newline_before && tokens.len() == first,
        });
        if interpolated {
            tokens.push(Token {
                kind: TokenKind::RParen,
                lexeme: ")".to_string(),
                line: self.line,
                col: self.col,
                newline_before: false,
            });
        }
        Ok(())
    }

    /// The tokens of one `${...}`, up to and including its closing brace.
    fn lex_interpolation(&mut self, tokens: &mut Vec<Token>) -> Result<(), LexError> {
        let mut depth = 0usize;
        let before = tokens.len();
        loop {
            let newline_before = self.skip_whitespace_and_comments();
            match self.peek() {
                None => return Err(self.error("unterminated '${' in string literal")),
                Some('}') if depth == 0 => {
                    if tokens.len() == before {
                        return Err(self.error("empty '${}' in string literal"));
                    }
                    self.advance();
                    return Ok(());
                }
                Some(c) => {
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                    }
                    self.lex_token(c, newline_before, tokens)?;
                }
            }
        }
    }

    fn lex_char(&mut self) -> Result<TokenKind, LexError> {
        let start = self.pos;
        self.last_token_start = start;
        self.advance();
        let c = match self.peek() {
            None => return Err(self.error("unterminated char literal")),
            Some('\\') => {
                self.advance();
                self.lex_escape()?
            }
            Some(c) => {
                self.advance();
                c
            }
        };
        if self.peek() != Some('\'') {
            return Err(
                self.error("expected ''' after one character. A text goes in double quotes.")
            );
        }
        self.advance();
        Ok(TokenKind::CharLiteral(c))
    }

    fn lex_escape(&mut self) -> Result<char, LexError> {
        match self.advance() {
            Some('n') => Ok('\n'),
            Some('t') => Ok('\t'),
            Some('r') => Ok('\r'),
            Some('\\') => Ok('\\'),
            Some('"') => Ok('"'),
            Some('$') => Ok('$'),
            Some('\'') => Ok('\''),
            Some('u') => {
                if self.peek() != Some('{') {
                    return Err(self.error("expected '{' after \\u"));
                }
                self.advance();
                let mut hex = String::new();
                while matches!(self.peek(), Some(c) if c != '}') {
                    hex.push(self.advance().unwrap());
                }
                if self.peek() != Some('}') {
                    return Err(self.error("unterminated unicode escape"));
                }
                self.advance();
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| self.error("invalid unicode escape"))?;
                char::from_u32(code).ok_or_else(|| self.error("invalid unicode code point"))
            }
            _ => Err(self.error("invalid escape sequence")),
        }
    }

    fn lex_ident_or_keyword(&mut self) -> TokenKind {
        let start = self.pos;
        self.last_token_start = start;
        while matches!(self.peek(), Some(c) if is_ident_continue(c)) {
            self.advance();
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        keyword_from_str(&text).unwrap_or_else(|| TokenKind::Ident(c_identifier(text)))
    }

    fn lex_operator_or_punct(&mut self) -> Result<TokenKind, LexError> {
        let start = self.pos;
        self.last_token_start = start;
        let c = self.advance().unwrap();
        use crate::ast::BinOp;
        use TokenKind::*;
        let kind = match c {
            '+' | '-' | '*' | '/' | '%' if self.peek() == Some('=') => {
                self.advance();
                CompoundEq(match c {
                    '+' => BinOp::Add,
                    '-' => BinOp::Sub,
                    '*' => BinOp::Mul,
                    '/' => BinOp::Div,
                    _ => BinOp::Rem,
                })
            }
            '+' => Plus,
            '-' => {
                if self.peek() == Some('>') {
                    self.advance();
                    Arrow
                } else {
                    Minus
                }
            }
            '*' => Star,
            '@' => At,
            '/' => Slash,
            '^' => Caret,
            '%' => Percent,
            '|' => Pipe,
            '&' => Amp,
            '=' => {
                if self.peek() == Some('=') {
                    self.advance();
                    EqEq
                } else if self.peek() == Some('>') {
                    self.advance();
                    FatArrow
                } else {
                    Eq
                }
            }
            '!' => {
                if self.peek() == Some('=') {
                    self.advance();
                    NotEq
                } else {
                    return Err(self.unexpected('!', " Write 'not x'."));
                }
            }
            '<' => {
                if self.peek() == Some('=') {
                    self.advance();
                    LtEq
                } else {
                    Lt
                }
            }
            '>' => {
                if self.peek() == Some('=') {
                    self.advance();
                    GtEq
                } else {
                    Gt
                }
            }
            ':' => {
                if self.peek() == Some(':') {
                    self.advance();
                    ColonColon
                } else {
                    Colon
                }
            }
            ',' => Comma,
            '.' => Dot,
            '(' => LParen,
            ')' => RParen,
            '{' => LBrace,
            '}' => RBrace,
            '[' => LBracket,
            ']' => RBracket,
            other => {
                let hint = match other {
                    ';' => " A statement ends with its line.",
                    '#' => " A comment starts with '//'.",
                    '?' => " Write 'if c { a } else { b }' to choose a value, and 'try f()' to pass an error on.",
                    '`' => " A text goes in double quotes, with its values as \"${x}\".",
                    _ => "",
                };
                return Err(self.unexpected(other, hint));
            }
        };
        Ok(kind)
    }

    /// The character just read has no place in a program.
    fn unexpected(&self, character: char, hint: &str) -> LexError {
        let mut error = self.error(&format!("unexpected character '{character}'.{hint}"));
        error.col = error.col.saturating_sub(1).max(1);
        error
    }

    fn error(&self, message: &str) -> LexError {
        LexError {
            message: message.to_string(),
            line: self.line,
            col: self.col,
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
