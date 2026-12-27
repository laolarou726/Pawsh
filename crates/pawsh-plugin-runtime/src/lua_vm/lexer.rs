//! Pure-Rust Lua 5.x lexer.

use crate::api::RuntimeError;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    // Keywords
    Local,
    Function,
    End,
    If,
    Then,
    ElseIf,
    Else,
    While,
    Do,
    For,
    In,
    Repeat,
    Until,
    Return,
    Break,
    And,
    Or,
    Not,
    True,
    False,
    Nil,
    // Operators & punctuation
    Plus,
    Minus,
    Star,
    Slash,
    SlashSlash,
    Percent,
    Caret,
    Hash,
    EqEq,
    TildeEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Eq,
    Dot,
    DotDot,
    Colon,
    Comma,
    Semi,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Eof,
}

pub(super) fn tokenize(src: &str) -> Result<Vec<Token>, RuntimeError> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Comments: `--[[ ... ]]` or `-- ...`
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            if i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b'[' {
                i += 2;
                let mut closed = false;
                while i + 1 < bytes.len() {
                    if bytes[i] == b']' && bytes[i + 1] == b']' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(RuntimeError::LuaSyntax(
                        "unterminated block comment `--[[`".to_string(),
                    ));
                }
            } else {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }

        // Multiline string `[[...]]`
        if b == b'[' && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            if i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
            let start = i;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b']' && bytes[i + 1] == b']' {
                    let s = src[start..i].to_string();
                    tokens.push(Token::Str(s));
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(RuntimeError::LuaSyntax(
                    "unterminated long string `[[`".to_string(),
                ));
            }
            continue;
        }

        // Quoted strings
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while let Some(ch) = src[i..].chars().next() {
                if ch as u32 == u32::from(quote) {
                    i += ch.len_utf8();
                    closed = true;
                    break;
                }
                if ch == '\\' {
                    i += 1;
                    let Some(esc) = src[i..].chars().next() else {
                        break;
                    };
                    i += esc.len_utf8();
                    match esc {
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '\\' => s.push('\\'),
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '0' => s.push('\0'),
                        other => s.push(other),
                    }
                } else {
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err(RuntimeError::LuaSyntax(
                    "unterminated string literal".to_string(),
                ));
            }
            tokens.push(Token::Str(s));
            continue;
        }

        // Numbers
        if b.is_ascii_digit() {
            let start = i;
            if b == b'0' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'x' | b'X') {
                i += 2;
                let hex_start = i;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let val = i64::from_str_radix(&src[hex_start..i], 16)
                    .map_err(|e| RuntimeError::LuaSyntax(format!("invalid hex literal: {e}")))?;
                tokens.push(Token::Int(val));
            } else {
                let mut is_float = false;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < bytes.len()
                    && bytes[i] == b'.'
                    && i + 1 < bytes.len()
                    && bytes[i + 1].is_ascii_digit()
                {
                    is_float = true;
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                    is_float = true;
                    i += 1;
                    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                        i += 1;
                    }
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let slice = &src[start..i];
                if is_float {
                    let v = slice.parse::<f64>().map_err(|e| {
                        RuntimeError::LuaSyntax(format!("invalid float '{slice}': {e}"))
                    })?;
                    tokens.push(Token::Float(v));
                } else {
                    let v = slice.parse::<i64>().map_err(|e| {
                        RuntimeError::LuaSyntax(format!("invalid integer '{slice}': {e}"))
                    })?;
                    tokens.push(Token::Int(v));
                }
            }
            continue;
        }

        // Identifiers & keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &src[start..i];
            let tok = match ident {
                "local" => Token::Local,
                "function" => Token::Function,
                "end" => Token::End,
                "if" => Token::If,
                "then" => Token::Then,
                "elseif" => Token::ElseIf,
                "else" => Token::Else,
                "while" => Token::While,
                "do" => Token::Do,
                "for" => Token::For,
                "in" => Token::In,
                "repeat" => Token::Repeat,
                "until" => Token::Until,
                "return" => Token::Return,
                "break" => Token::Break,
                "and" => Token::And,
                "or" => Token::Or,
                "not" => Token::Not,
                "true" => Token::True,
                "false" => Token::False,
                "nil" => Token::Nil,
                _ => Token::Ident(ident.to_string()),
            };
            tokens.push(tok);
            continue;
        }

        // Two-char & one-char operators
        let next = bytes.get(i + 1).copied();
        match (b, next) {
            (b'/', Some(b'/')) => {
                tokens.push(Token::SlashSlash);
                i += 2;
            }
            (b'=', Some(b'=')) => {
                tokens.push(Token::EqEq);
                i += 2;
            }
            (b'~', Some(b'=')) => {
                tokens.push(Token::TildeEq);
                i += 2;
            }
            (b'<', Some(b'=')) => {
                tokens.push(Token::LtEq);
                i += 2;
            }
            (b'>', Some(b'=')) => {
                tokens.push(Token::GtEq);
                i += 2;
            }
            (b'.', Some(b'.')) => {
                tokens.push(Token::DotDot);
                i += 2;
            }
            (b'+', _) => {
                tokens.push(Token::Plus);
                i += 1;
            }
            (b'-', _) => {
                tokens.push(Token::Minus);
                i += 1;
            }
            (b'*', _) => {
                tokens.push(Token::Star);
                i += 1;
            }
            (b'/', _) => {
                tokens.push(Token::Slash);
                i += 1;
            }
            (b'%', _) => {
                tokens.push(Token::Percent);
                i += 1;
            }
            (b'^', _) => {
                tokens.push(Token::Caret);
                i += 1;
            }
            (b'#', _) => {
                tokens.push(Token::Hash);
                i += 1;
            }
            (b'<', _) => {
                tokens.push(Token::Lt);
                i += 1;
            }
            (b'>', _) => {
                tokens.push(Token::Gt);
                i += 1;
            }
            (b'=', _) => {
                tokens.push(Token::Eq);
                i += 1;
            }
            (b'.', _) => {
                tokens.push(Token::Dot);
                i += 1;
            }
            (b':', _) => {
                tokens.push(Token::Colon);
                i += 1;
            }
            (b',', _) => {
                tokens.push(Token::Comma);
                i += 1;
            }
            (b';', _) => {
                tokens.push(Token::Semi);
                i += 1;
            }
            (b'(', _) => {
                tokens.push(Token::LParen);
                i += 1;
            }
            (b')', _) => {
                tokens.push(Token::RParen);
                i += 1;
            }
            (b'{', _) => {
                tokens.push(Token::LBrace);
                i += 1;
            }
            (b'}', _) => {
                tokens.push(Token::RBrace);
                i += 1;
            }
            (b'[', _) => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            (b']', _) => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            _ => {
                let ch = src[i..].chars().next().unwrap_or('?');
                return Err(RuntimeError::LuaSyntax(format!(
                    "unexpected character '{ch}' at byte offset {i}"
                )));
            }
        }
    }
    tokens.push(Token::Eof);
    Ok(tokens)
}
