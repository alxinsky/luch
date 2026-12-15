use crate::diag::Diagnostic;
use crate::span::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Int(i64),
    Str(String),
    Ident(String),
    KwConst,
    KwIf,
    KwElse,
    KwWhile,
    KwReturn,
    KwTry,
    KwCatch,
    KwFail,
    KwTrue,
    KwFalse,
    KwInt,
    KwBool,
    KwString,
    KwVoid,
    KwStruct,
    KwEnum,
    KwInterface,
    KwSwitch,
    KwCase,
    KwDefault,
    KwIs,
    KwInout,
    KwTake,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Semicolon,
    Dot,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    Bang,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Eof,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    let mut lexer = Lexer {
        source,
        pos: 0,
        tokens: Vec::new(),
    };
    lexer.run()?;
    Ok(lexer.tokens)
}

struct Lexer<'a> {
    source: &'a str,
    pos: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, s: &str) -> bool {
        self.source[self.pos..].starts_with(s)
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.tokens.push(Token {
            kind,
            span: Span::new(start, self.pos),
        });
    }

    fn run(&mut self) -> Result<(), Diagnostic> {
        loop {
            self.skip_whitespace_and_comments()?;
            let start = self.pos;
            let ch = match self.peek() {
                Some(ch) => ch,
                None => {
                    self.tokens.push(Token {
                        kind: TokenKind::Eof,
                        span: Span::new(self.source.len(), self.source.len()),
                    });
                    return Ok(());
                }
            };

            match ch {
                '(' | ')' | '{' | '}' | ',' | ';' | '.' | ':' | '+' | '-' | '*' | '/' | '%' => {
                    self.bump();
                    let kind = match ch {
                        '(' => TokenKind::LParen,
                        ')' => TokenKind::RParen,
                        '{' => TokenKind::LBrace,
                        '}' => TokenKind::RBrace,
                        ',' => TokenKind::Comma,
                        ';' => TokenKind::Semicolon,
                        '.' => TokenKind::Dot,
                        ':' => TokenKind::Colon,
                        '+' => TokenKind::Plus,
                        '-' => TokenKind::Minus,
                        '*' => TokenKind::Star,
                        '/' => TokenKind::Slash,
                        '%' => TokenKind::Percent,
                        _ => unreachable!(),
                    };
                    self.push(kind, start);
                }
                '=' => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        self.push(TokenKind::EqEq, start);
                    } else {
                        self.push(TokenKind::Eq, start);
                    }
                }
                '!' => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        self.push(TokenKind::BangEq, start);
                    } else {
                        self.push(TokenKind::Bang, start);
                    }
                }
                '<' => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        self.push(TokenKind::LtEq, start);
                    } else {
                        self.push(TokenKind::Lt, start);
                    }
                }
                '>' => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        self.push(TokenKind::GtEq, start);
                    } else {
                        self.push(TokenKind::Gt, start);
                    }
                }
                '&' => {
                    self.bump();
                    if self.peek() == Some('&') {
                        self.bump();
                        self.push(TokenKind::AndAnd, start);
                    } else {
                        return Err(Diagnostic::new(Span::new(start, self.pos), "expected '&&'"));
                    }
                }
                '|' => {
                    self.bump();
                    if self.peek() == Some('|') {
                        self.bump();
                        self.push(TokenKind::OrOr, start);
                    } else {
                        return Err(Diagnostic::new(Span::new(start, self.pos), "expected '||'"));
                    }
                }
                '"' => self.lex_string()?,
                c if c.is_ascii_digit() => self.lex_number()?,
                c if c.is_ascii_alphabetic() || c == '_' => self.lex_ident(),
                other => {
                    self.bump();
                    return Err(Diagnostic::new(
                        Span::new(start, self.pos),
                        format!("unexpected character '{}'", other),
                    ));
                }
            }
        }
    }

    fn skip_whitespace_and_comments(&mut self) -> Result<(), Diagnostic> {
        loop {
            match self.peek() {
                Some(ch) if ch.is_whitespace() => {
                    self.bump();
                }
                Some('/') if self.starts_with("//") => {
                    while let Some(ch) = self.peek() {
                        if ch == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                Some('/') if self.starts_with("/*") => {
                    let start = self.pos;
                    self.pos += 2;
                    let mut depth = 1usize;
                    while depth > 0 {
                        if self.pos >= self.source.len() {
                            return Err(Diagnostic::new(
                                Span::new(start, self.source.len()),
                                "unterminated block comment",
                            ));
                        }
                        if self.starts_with("/*") {
                            depth += 1;
                            self.pos += 2;
                        } else if self.starts_with("*/") {
                            depth -= 1;
                            self.pos += 2;
                        } else {
                            self.bump();
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn lex_ident(&mut self) {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                self.bump();
            } else {
                break;
            }
        }
        let text = &self.source[start..self.pos];
        let kind = match text {
            "const" => TokenKind::KwConst,
            "if" => TokenKind::KwIf,
            "else" => TokenKind::KwElse,
            "while" => TokenKind::KwWhile,
            "return" => TokenKind::KwReturn,
            "try" => TokenKind::KwTry,
            "catch" => TokenKind::KwCatch,
            "fail" => TokenKind::KwFail,
            "true" => TokenKind::KwTrue,
            "false" => TokenKind::KwFalse,
            "int" => TokenKind::KwInt,
            "bool" => TokenKind::KwBool,
            "string" => TokenKind::KwString,
            "void" => TokenKind::KwVoid,
            "struct" => TokenKind::KwStruct,
            "enum" => TokenKind::KwEnum,
            "interface" => TokenKind::KwInterface,
            "switch" => TokenKind::KwSwitch,
            "case" => TokenKind::KwCase,
            "default" => TokenKind::KwDefault,
            "is" => TokenKind::KwIs,
            "inout" => TokenKind::KwInout,
            "take" => TokenKind::KwTake,
            _ => TokenKind::Ident(text.to_string()),
        };
        self.push(kind, start);
    }

    fn lex_number(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        let mut base: u128 = 10;
        if self.peek() == Some('0') {
            match self.source.as_bytes().get(self.pos + 1).copied() {
                Some(b'x') | Some(b'X') => {
                    base = 16;
                    self.pos += 2;
                }
                Some(b'b') | Some(b'B') => {
                    base = 2;
                    self.pos += 2;
                }
                Some(b'o') | Some(b'O') => {
                    base = 8;
                    self.pos += 2;
                }
                _ => {}
            }
        }

        let mut value: u128 = 0;
        let mut overflow = false;
        let mut digits = 0usize;
        let mut last_was_digit = false;

        loop {
            match self.peek() {
                Some('_') => {
                    if !last_was_digit {
                        return Err(Diagnostic::new(
                            Span::new(start, self.pos + 1),
                            "invalid integer literal",
                        ));
                    }
                    self.bump();
                    last_was_digit = false;
                }
                Some(ch) if digit_value(ch, base).is_some() => {
                    let digit = digit_value(ch, base).unwrap() as u128;
                    self.bump();
                    match value.checked_mul(base).and_then(|v| v.checked_add(digit)) {
                        Some(v) => value = v,
                        None => overflow = true,
                    }
                    digits += 1;
                    last_was_digit = true;
                }
                _ => break,
            }
        }

        if digits == 0 || !last_was_digit {
            return Err(Diagnostic::new(
                Span::new(start, self.pos),
                "invalid integer literal",
            ));
        }
        if overflow || value > i64::MAX as u128 {
            return Err(Diagnostic::new(
                Span::new(start, self.pos),
                "integer literal out of range",
            ));
        }
        self.push(TokenKind::Int(value as i64), start);
        Ok(())
    }

    fn lex_string(&mut self) -> Result<(), Diagnostic> {
        let start = self.pos;
        self.bump(); // opening quote
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => {
                    return Err(Diagnostic::new(
                        Span::new(start, self.pos),
                        "unterminated string literal",
                    ));
                }
                Some('"') => {
                    self.bump();
                    self.push(TokenKind::Str(out), start);
                    return Ok(());
                }
                Some('\\') => {
                    let esc_start = self.pos;
                    self.bump();
                    let Some(esc) = self.bump() else {
                        return Err(Diagnostic::new(
                            Span::new(start, self.pos),
                            "unterminated string literal",
                        ));
                    };
                    match esc {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        '0' => out.push('\0'),
                        'x' => {
                            let hi = self.bump().and_then(|c| c.to_digit(16));
                            let lo = self.bump().and_then(|c| c.to_digit(16));
                            match (hi, lo) {
                                (Some(hi), Some(lo)) => {
                                    let code = hi * 16 + lo;
                                    out.push(char::from_u32(code).ok_or_else(|| {
                                        Diagnostic::new(
                                            Span::new(esc_start, self.pos),
                                            "invalid escape sequence",
                                        )
                                    })?);
                                }
                                _ => {
                                    return Err(Diagnostic::new(
                                        Span::new(esc_start, self.pos),
                                        "invalid escape sequence",
                                    ));
                                }
                            }
                        }
                        'u' => {
                            if self.bump() != Some('{') {
                                return Err(Diagnostic::new(
                                    Span::new(esc_start, self.pos),
                                    "invalid escape sequence",
                                ));
                            }
                            let digits_start = self.pos;
                            while matches!(self.peek(), Some(c) if c.is_ascii_hexdigit()) {
                                self.bump();
                            }
                            let digit_count = self.pos - digits_start;
                            if digit_count == 0 || digit_count > 6 || self.bump() != Some('}') {
                                return Err(Diagnostic::new(
                                    Span::new(esc_start, self.pos),
                                    "invalid escape sequence",
                                ));
                            }
                            let code = u32::from_str_radix(
                                &self.source[digits_start..digits_start + digit_count],
                                16,
                            )
                            .ok()
                            .and_then(char::from_u32);
                            match code {
                                Some(c) => out.push(c),
                                None => {
                                    return Err(Diagnostic::new(
                                        Span::new(esc_start, self.pos),
                                        "invalid escape sequence",
                                    ));
                                }
                            }
                        }
                        _ => {
                            return Err(Diagnostic::new(
                                Span::new(esc_start, self.pos),
                                "invalid escape sequence",
                            ));
                        }
                    }
                }
                Some(ch) => {
                    self.bump();
                    out.push(ch);
                }
            }
        }
    }
}

fn digit_value(ch: char, base: u128) -> Option<u32> {
    let v = ch.to_digit(36)?;
    if (v as u128) < base {
        Some(v)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn lexes_keywords_identifiers_numbers_and_punctuation() {
        assert_eq!(
            kinds("const int x = 0x1f + 0b1010 + 0o17 + 1_000;"),
            vec![
                TokenKind::KwConst,
                TokenKind::KwInt,
                TokenKind::Ident("x".into()),
                TokenKind::Eq,
                TokenKind::Int(31),
                TokenKind::Plus,
                TokenKind::Int(10),
                TokenKind::Plus,
                TokenKind::Int(15),
                TokenKind::Plus,
                TokenKind::Int(1000),
                TokenKind::Semicolon,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn skips_nested_block_comments_and_line_comments() {
        assert_eq!(
            kinds("1 /* a /* b */ c */ + 2 // done\n"),
            vec![
                TokenKind::Int(1),
                TokenKind::Plus,
                TokenKind::Int(2),
                TokenKind::Eof,
            ]
        );
        assert_eq!(
            kinds("1 /// doc\n + 2"),
            vec![
                TokenKind::Int(1),
                TokenKind::Plus,
                TokenKind::Int(2),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn decodes_string_escapes() {
        assert_eq!(
            kinds("\"hi\\n\\x41\\u{3b1}\""),
            vec![TokenKind::Str("hi\nAα".into()), TokenKind::Eof]
        );
        assert_eq!(
            kinds("\"\\t\\r\\\\\\\"\\0\""),
            vec![TokenKind::Str("\t\r\\\"\0".into()), TokenKind::Eof]
        );
    }

    #[test]
    fn reports_lexical_errors() {
        assert_eq!(lex("1 @ 2").unwrap_err().span, Span::new(2, 3));
        assert_eq!(
            lex("\"oops").unwrap_err().message,
            "unterminated string literal"
        );
        assert_eq!(
            lex("/* a /* b */").unwrap_err().message,
            "unterminated block comment"
        );
        assert_eq!(
            lex("9223372036854775808").unwrap_err().message,
            "integer literal out of range"
        );
        assert!(lex("1_").is_err());
        assert!(lex("0x_1").is_err());
        assert!(lex("1 & 2").is_err());
        assert!(lex("1 | 2").is_err());
        assert!(lex("\"line\nbreak\"").is_err());
    }

    #[test]
    fn lexes_m1_keywords_and_punctuation() {
        assert_eq!(
            kinds("struct enum switch case default is . :"),
            vec![
                TokenKind::KwStruct,
                TokenKind::KwEnum,
                TokenKind::KwSwitch,
                TokenKind::KwCase,
                TokenKind::KwDefault,
                TokenKind::KwIs,
                TokenKind::Dot,
                TokenKind::Colon,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn lexes_m2_parameter_keywords() {
        assert_eq!(
            kinds("inout take"),
            vec![TokenKind::KwInout, TokenKind::KwTake, TokenKind::Eof]
        );
    }

    #[test]
    fn lexes_m3_interface_keyword() {
        assert_eq!(
            kinds("interface"),
            vec![TokenKind::KwInterface, TokenKind::Eof]
        );
    }

    #[test]
    fn lexes_m4_error_keywords() {
        assert_eq!(
            kinds("try catch fail"),
            vec![
                TokenKind::KwTry,
                TokenKind::KwCatch,
                TokenKind::KwFail,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn spans_are_exact_byte_ranges() {
        let tokens = lex("  abc").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Ident("abc".into()));
        assert_eq!(tokens[0].span, Span::new(2, 5));
        let eof = tokens.last().unwrap();
        assert_eq!(eof.kind, TokenKind::Eof);
        assert_eq!(eof.span, Span::new(5, 5));
    }
}
