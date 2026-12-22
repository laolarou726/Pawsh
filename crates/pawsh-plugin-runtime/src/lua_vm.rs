//! Pure-Rust sandboxed Lua 5.x subset lexer, recursive-descent AST parser, and fuel-metered
//! tree-walk evaluator exposing the capability-gated `pawsh.*` host API table.
//!
//! Zero C / external VM dependencies and zero OS/filesystem/network escape hatches (`io`, `os`,
//! `package`, `debug`, `dofile`, `loadfile` are intentionally absent).

use crate::api::{
    ExternalCommandRegistration, ExternalKeybindingRegistration, ExternalSettingKind,
    ExternalStatusAlign, ExternalTone, PluginHostBridge, RuntimeError,
};
use crate::manifest::SandboxLimits;
use parking_lot::Mutex;
use pawsh_core::PluginId;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Values & Tables
// ---------------------------------------------------------------------------

/// Hashable/orderable key in a [`LuaTable`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LuaKey {
    Int(i64),
    Bool(bool),
    Str(String),
}

/// Ordered, capacity-bounded Lua table backed by a deterministic `BTreeMap`.
#[derive(Clone, Debug, Default)]
pub struct LuaTable {
    entries: BTreeMap<LuaKey, LuaValue>,
}

impl LuaTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &LuaKey) -> LuaValue {
        self.entries.get(key).cloned().unwrap_or(LuaValue::Nil)
    }

    pub fn get_str(&self, key: &str) -> LuaValue {
        self.get(&LuaKey::Str(key.to_string()))
    }

    pub fn set(&mut self, key: LuaKey, value: LuaValue, max_entries: usize) -> Result<(), String> {
        if matches!(value, LuaValue::Nil) {
            self.entries.remove(&key);
            return Ok(());
        }
        if !self.entries.contains_key(&key) && self.entries.len() >= max_entries {
            return Err(format!(
                "table exceeded maximum entry limit ({max_entries})"
            ));
        }
        self.entries.insert(key, value);
        Ok(())
    }

    /// Lua `#t` sequence length: largest `n >= 0` with contiguous non-nil `1..=n`.
    pub fn seq_len(&self) -> usize {
        let mut n = 0usize;
        while n
            .checked_add(1)
            .and_then(|next| i64::try_from(next).ok())
            .is_some_and(|k| self.entries.contains_key(&LuaKey::Int(k)))
        {
            n += 1;
        }
        n
    }

    pub fn pairs(&self) -> Vec<(LuaValue, LuaValue)> {
        self.entries
            .iter()
            .map(|(k, v)| {
                let kv = match k {
                    LuaKey::Int(i) => LuaValue::Int(*i),
                    LuaKey::Bool(b) => LuaValue::Bool(*b),
                    LuaKey::Str(s) => LuaValue::Str(s.clone()),
                };
                (kv, v.clone())
            })
            .collect()
    }

    pub fn ipairs(&self) -> Vec<(i64, LuaValue)> {
        let mut out = Vec::new();
        let mut i = 1i64;
        while let Some(v) = self.entries.get(&LuaKey::Int(i)) {
            out.push((i, v.clone()));
            i += 1;
        }
        out
    }

    pub fn to_json(&self) -> serde_json::Value {
        let seq_n = self.seq_len();
        if seq_n > 0 && seq_n == self.entries.len() {
            let mut arr = Vec::with_capacity(seq_n);
            for i in 1..=seq_n {
                arr.push(
                    i64::try_from(i)
                        .ok()
                        .and_then(|k| self.entries.get(&LuaKey::Int(k)))
                        .map_or(serde_json::Value::Null, LuaValue::to_json),
                );
            }
            serde_json::Value::Array(arr)
        } else {
            let mut map = serde_json::Map::new();
            for (k, v) in &self.entries {
                let ks = match k {
                    LuaKey::Int(i) => i.to_string(),
                    LuaKey::Bool(b) => b.to_string(),
                    LuaKey::Str(s) => s.clone(),
                };
                map.insert(ks, v.to_json());
            }
            serde_json::Value::Object(map)
        }
    }
}

/// Lexically scoped environment frame for closures and local variables.
#[derive(Debug)]
struct Scope {
    vars: HashMap<String, LuaValue>,
    parent: Option<Arc<Mutex<Scope>>>,
}

impl Scope {
    fn new(parent: Option<Arc<Mutex<Scope>>>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            vars: HashMap::new(),
            parent,
        }))
    }
}

/// First-class user-defined Lua closure capturing its lexical environment.
#[derive(Clone)]
pub struct LuaClosure {
    params: Vec<String>,
    body: Vec<Stmt>,
    env: Arc<Mutex<Scope>>,
}

impl fmt::Debug for LuaClosure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LuaClosure")
            .field("params", &self.params)
            .finish_non_exhaustive()
    }
}

/// Runtime value in the sandboxed Lua VM (`Send + Sync`).
#[derive(Clone)]
pub enum LuaValue {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Table(Arc<Mutex<LuaTable>>),
    Closure(Arc<LuaClosure>),
    Builtin(&'static str),
}

impl fmt::Debug for LuaValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nil => f.write_str("nil"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(i) => write!(f, "{i}"),
            Self::Float(n) => write!(f, "{n}"),
            Self::Str(s) => write!(f, "{s:?}"),
            Self::Table(_) => f.write_str("<table>"),
            Self::Closure(_) => f.write_str("<function>"),
            Self::Builtin(name) => write!(f, "<builtin:{name}>"),
        }
    }
}

impl LuaValue {
    pub fn is_truthy(&self) -> bool {
        !matches!(self, Self::Nil | Self::Bool(false))
    }

    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Nil => "nil",
            Self::Bool(_) => "boolean",
            Self::Int(_) | Self::Float(_) => "number",
            Self::Str(_) => "string",
            Self::Table(_) => "table",
            Self::Closure(_) | Self::Builtin(_) => "function",
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(*i as f64),
            Self::Float(f) => Some(*f),
            Self::Str(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            Self::Float(f) if f.fract() == 0.0 => Some(lua_f64_to_i64(*f)),
            Self::Str(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn to_lua_string(&self) -> String {
        match self {
            Self::Nil => "nil".to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Int(i) => i.to_string(),
            Self::Float(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{n:.1}")
                } else {
                    n.to_string()
                }
            }
            Self::Str(s) => s.clone(),
            Self::Table(_) => "table".to_string(),
            Self::Closure(_) | Self::Builtin(_) => "function".to_string(),
        }
    }

    fn to_key(&self) -> Result<LuaKey, String> {
        match self {
            Self::Int(i) => Ok(LuaKey::Int(*i)),
            Self::Float(f) if f.is_finite() && f.fract() == 0.0 => {
                Ok(LuaKey::Int(lua_f64_to_i64(*f)))
            }
            Self::Bool(b) => Ok(LuaKey::Bool(*b)),
            Self::Str(s) => Ok(LuaKey::Str(s.clone())),
            other => Err(format!(
                "unsupported table key of type {}",
                other.type_name()
            )),
        }
    }

    pub fn lua_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Nil, Self::Nil) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Int(a), Self::Float(b)) => (*a as f64) == *b,
            (Self::Float(a), Self::Int(b)) => *a == (*b as f64),
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Table(a), Self::Table(b)) => Arc::ptr_eq(a, b),
            (Self::Closure(a), Self::Closure(b)) => Arc::ptr_eq(a, b),
            (Self::Builtin(a), Self::Builtin(b)) => a == b,
            _ => false,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Nil | Self::Closure(_) | Self::Builtin(_) => serde_json::Value::Null,
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Int(i) => serde_json::Value::Number((*i).into()),
            Self::Float(f) => serde_json::Number::from_f64(*f)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
            Self::Str(s) => serde_json::Value::String(s.clone()),
            Self::Table(t) => t.lock().to_json(),
        }
    }

    pub fn from_json(val: &serde_json::Value, max_entries: usize) -> Result<Self, String> {
        match val {
            serde_json::Value::Null => Ok(Self::Nil),
            serde_json::Value::Bool(b) => Ok(Self::Bool(*b)),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(Self::Int(i))
                } else if let Some(f) = n.as_f64() {
                    Ok(Self::Float(f))
                } else {
                    Ok(Self::Nil)
                }
            }
            serde_json::Value::String(s) => Ok(Self::Str(s.clone())),
            serde_json::Value::Array(items) => {
                let mut t = LuaTable::new();
                for (idx, item) in items.iter().enumerate() {
                    t.set(
                        LuaKey::Int(usize_to_lua_i64(idx + 1)),
                        Self::from_json(item, max_entries)?,
                        max_entries,
                    )?;
                }
                Ok(Self::Table(Arc::new(Mutex::new(t))))
            }
            serde_json::Value::Object(map) => {
                let mut t = LuaTable::new();
                for (k, v) in map {
                    t.set(
                        LuaKey::Str(k.clone()),
                        Self::from_json(v, max_entries)?,
                        max_entries,
                    )?;
                }
                Ok(Self::Table(Arc::new(Mutex::new(t))))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Token {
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

fn tokenize(src: &str) -> Result<Vec<Token>, RuntimeError> {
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

// ---------------------------------------------------------------------------
// AST & Recursive-Descent Parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Expr {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Var(String),
    Table(Vec<TableField>),
    Func {
        params: Vec<String>,
        body: Vec<Stmt>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Index {
        target: Box<Expr>,
        key: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: String,
        args: Vec<Expr>,
    },
}

#[derive(Clone, Debug)]
enum TableField {
    Indexed(Expr, Expr),
    Named(String, Expr),
    Positional(Expr),
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp {
    Neg,
    Not,
    Len,
}

#[derive(Clone, Copy, Debug)]
enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug)]
enum AssignTarget {
    Var(String),
    Index(Expr, Expr),
}

#[derive(Clone, Debug)]
enum Stmt {
    Local {
        names: Vec<String>,
        values: Vec<Expr>,
    },
    Assign {
        targets: Vec<AssignTarget>,
        values: Vec<Expr>,
    },
    ExprCall(Expr),
    DoBlock(Vec<Stmt>),
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Vec<Stmt>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    Repeat {
        body: Vec<Stmt>,
        cond: Expr,
    },
    ForNumeric {
        var: String,
        start: Expr,
        stop: Expr,
        step: Option<Expr>,
        body: Vec<Stmt>,
    },
    ForGeneric {
        vars: Vec<String>,
        iter_expr: Expr,
        body: Vec<Stmt>,
    },
    Return(Vec<Expr>),
    Break,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    const fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens.get(self.pos + offset).unwrap_or(&Token::Eof)
    }

    fn next_tok(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn expect(&mut self, expected: &Token) -> Result<(), RuntimeError> {
        if self.peek() == expected {
            self.next_tok();
            Ok(())
        } else {
            Err(RuntimeError::LuaSyntax(format!(
                "expected {expected:?}, found {:?}",
                self.peek()
            )))
        }
    }

    fn expect_ident(&mut self) -> Result<String, RuntimeError> {
        match self.next_tok() {
            Token::Ident(s) => Ok(s),
            other => Err(RuntimeError::LuaSyntax(format!(
                "expected identifier, found {other:?}"
            ))),
        }
    }

    fn parse_chunk(&mut self) -> Result<Vec<Stmt>, RuntimeError> {
        let stmts = self.parse_block()?;
        if *self.peek() != Token::Eof {
            return Err(RuntimeError::LuaSyntax(format!(
                "unexpected token {:?}",
                self.peek()
            )));
        }
        Ok(stmts)
    }

    fn is_block_end(tok: &Token) -> bool {
        matches!(
            tok,
            Token::End | Token::Else | Token::ElseIf | Token::Until | Token::Eof
        )
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, RuntimeError> {
        let mut stmts = Vec::new();
        while !Self::is_block_end(self.peek()) {
            while *self.peek() == Token::Semi {
                self.next_tok();
            }
            if Self::is_block_end(self.peek()) {
                break;
            }
            stmts.push(self.parse_stmt()?);
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, RuntimeError> {
        match self.peek() {
            Token::Local => self.parse_local(),
            Token::Function => self.parse_func_stmt(),
            Token::If => self.parse_if(),
            Token::While => self.parse_while(),
            Token::Repeat => self.parse_repeat(),
            Token::For => self.parse_for(),
            Token::Do => {
                self.next_tok();
                let body = self.parse_block()?;
                self.expect(&Token::End)?;
                Ok(Stmt::DoBlock(body))
            }
            Token::Return => {
                self.next_tok();
                let mut vals = Vec::new();
                if !Self::is_block_end(self.peek()) && *self.peek() != Token::Semi {
                    vals = self.parse_expr_list()?;
                }
                if *self.peek() == Token::Semi {
                    self.next_tok();
                }
                Ok(Stmt::Return(vals))
            }
            Token::Break => {
                self.next_tok();
                Ok(Stmt::Break)
            }
            _ => self.parse_assign_or_call(),
        }
    }

    fn parse_local(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::Local)?;
        if *self.peek() == Token::Function {
            self.next_tok();
            let name = self.expect_ident()?;
            let (params, body) = self.parse_func_params_and_body(false)?;
            return Ok(Stmt::Local {
                names: vec![name],
                values: vec![Expr::Func { params, body }],
            });
        }
        let mut names = vec![self.expect_ident()?];
        while *self.peek() == Token::Comma {
            self.next_tok();
            names.push(self.expect_ident()?);
        }
        let values = if *self.peek() == Token::Eq {
            self.next_tok();
            self.parse_expr_list()?
        } else {
            Vec::new()
        };
        Ok(Stmt::Local { names, values })
    }

    fn parse_func_stmt(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::Function)?;
        let first = self.expect_ident()?;
        let mut target = AssignTarget::Var(first);
        let mut is_method = false;
        while *self.peek() == Token::Dot {
            self.next_tok();
            let field = self.expect_ident()?;
            let base = target_to_expr(target);
            target = AssignTarget::Index(base, Expr::Str(field));
        }
        if *self.peek() == Token::Colon {
            self.next_tok();
            let method = self.expect_ident()?;
            let base = target_to_expr(target);
            target = AssignTarget::Index(base, Expr::Str(method));
            is_method = true;
        }
        let (params, body) = self.parse_func_params_and_body(is_method)?;
        Ok(Stmt::Assign {
            targets: vec![target],
            values: vec![Expr::Func { params, body }],
        })
    }

    fn parse_func_params_and_body(
        &mut self,
        inject_self: bool,
    ) -> Result<(Vec<String>, Vec<Stmt>), RuntimeError> {
        self.expect(&Token::LParen)?;
        let mut params = Vec::new();
        if inject_self {
            params.push("self".to_string());
        }
        if *self.peek() != Token::RParen {
            params.push(self.expect_ident()?);
            while *self.peek() == Token::Comma {
                self.next_tok();
                if *self.peek() == Token::RParen {
                    break;
                }
                params.push(self.expect_ident()?);
            }
        }
        self.expect(&Token::RParen)?;
        let body = self.parse_block()?;
        self.expect(&Token::End)?;
        Ok((params, body))
    }

    fn parse_if(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::If)?;
        let mut branches = Vec::new();
        let cond = self.parse_expr()?;
        self.expect(&Token::Then)?;
        let body = self.parse_block()?;
        branches.push((cond, body));

        while *self.peek() == Token::ElseIf {
            self.next_tok();
            let c = self.parse_expr()?;
            self.expect(&Token::Then)?;
            let b = self.parse_block()?;
            branches.push((c, b));
        }
        let else_body = if *self.peek() == Token::Else {
            self.next_tok();
            self.parse_block()?
        } else {
            Vec::new()
        };
        self.expect(&Token::End)?;
        Ok(Stmt::If {
            branches,
            else_body,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::While)?;
        let cond = self.parse_expr()?;
        self.expect(&Token::Do)?;
        let body = self.parse_block()?;
        self.expect(&Token::End)?;
        Ok(Stmt::While { cond, body })
    }

    fn parse_repeat(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::Repeat)?;
        let body = self.parse_block()?;
        self.expect(&Token::Until)?;
        let cond = self.parse_expr()?;
        Ok(Stmt::Repeat { body, cond })
    }

    fn parse_for(&mut self) -> Result<Stmt, RuntimeError> {
        self.expect(&Token::For)?;
        let first_var = self.expect_ident()?;
        if *self.peek() == Token::Eq {
            self.next_tok();
            let start = self.parse_expr()?;
            self.expect(&Token::Comma)?;
            let stop = self.parse_expr()?;
            let step = if *self.peek() == Token::Comma {
                self.next_tok();
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(&Token::Do)?;
            let body = self.parse_block()?;
            self.expect(&Token::End)?;
            Ok(Stmt::ForNumeric {
                var: first_var,
                start,
                stop,
                step,
                body,
            })
        } else {
            let mut vars = vec![first_var];
            while *self.peek() == Token::Comma {
                self.next_tok();
                vars.push(self.expect_ident()?);
            }
            self.expect(&Token::In)?;
            let iter_expr = self.parse_expr()?;
            // Consume optional extra expressions in generic-for list if any.
            while *self.peek() == Token::Comma {
                self.next_tok();
                let _ = self.parse_expr()?;
            }
            self.expect(&Token::Do)?;
            let body = self.parse_block()?;
            self.expect(&Token::End)?;
            Ok(Stmt::ForGeneric {
                vars,
                iter_expr,
                body,
            })
        }
    }

    fn parse_assign_or_call(&mut self) -> Result<Stmt, RuntimeError> {
        let first = self.parse_suffixed_expr()?;
        if matches!(self.peek(), Token::Eq | Token::Comma) {
            let mut targets = vec![expr_to_assign_target(first)?];
            while *self.peek() == Token::Comma {
                self.next_tok();
                let next_expr = self.parse_suffixed_expr()?;
                targets.push(expr_to_assign_target(next_expr)?);
            }
            self.expect(&Token::Eq)?;
            let values = self.parse_expr_list()?;
            Ok(Stmt::Assign { targets, values })
        } else if matches!(first, Expr::Call { .. } | Expr::MethodCall { .. }) {
            Ok(Stmt::ExprCall(first))
        } else {
            Err(RuntimeError::LuaSyntax(
                "expected assignment or function call statement".to_string(),
            ))
        }
    }

    fn parse_expr_list(&mut self) -> Result<Vec<Expr>, RuntimeError> {
        let mut exprs = vec![self.parse_expr()?];
        while *self.peek() == Token::Comma {
            self.next_tok();
            exprs.push(self.parse_expr()?);
        }
        Ok(exprs)
    }

    fn parse_expr(&mut self) -> Result<Expr, RuntimeError> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, RuntimeError> {
        let mut left = self.parse_and()?;
        while *self.peek() == Token::Or {
            self.next_tok();
            let right = self.parse_and()?;
            left = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, RuntimeError> {
        let mut left = self.parse_comparison()?;
        while *self.peek() == Token::And {
            self.next_tok();
            let right = self.parse_comparison()?;
            left = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, RuntimeError> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek() {
                Token::EqEq => BinaryOp::Eq,
                Token::TildeEq => BinaryOp::Ne,
                Token::Lt => BinaryOp::Lt,
                Token::LtEq => BinaryOp::Le,
                Token::Gt => BinaryOp::Gt,
                Token::GtEq => BinaryOp::Ge,
                _ => break,
            };
            self.next_tok();
            let right = self.parse_concat()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, RuntimeError> {
        let left = self.parse_additive()?;
        if *self.peek() == Token::DotDot {
            self.next_tok();
            let right = self.parse_concat()?;
            Ok(Expr::Binary {
                op: BinaryOp::Concat,
                left: Box::new(left),
                right: Box::new(right),
            })
        } else {
            Ok(left)
        }
    }

    fn parse_additive(&mut self) -> Result<Expr, RuntimeError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek() {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.next_tok();
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, RuntimeError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Token::Star => BinaryOp::Mul,
                Token::Slash => BinaryOp::Div,
                Token::SlashSlash => BinaryOp::FloorDiv,
                Token::Percent => BinaryOp::Mod,
                _ => break,
            };
            self.next_tok();
            let right = self.parse_unary()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, RuntimeError> {
        match self.peek() {
            Token::Minus => {
                self.next_tok();
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Token::Not => {
                self.next_tok();
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Token::Hash => {
                self.next_tok();
                Ok(Expr::Unary {
                    op: UnaryOp::Len,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            _ => self.parse_pow(),
        }
    }

    fn parse_pow(&mut self) -> Result<Expr, RuntimeError> {
        let base = self.parse_suffixed_expr()?;
        if *self.peek() == Token::Caret {
            self.next_tok();
            let exp = self.parse_unary()?;
            Ok(Expr::Binary {
                op: BinaryOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            })
        } else {
            Ok(base)
        }
    }

    fn parse_suffixed_expr(&mut self) -> Result<Expr, RuntimeError> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek() {
                Token::Dot => {
                    self.next_tok();
                    let field = self.expect_ident()?;
                    expr = Expr::Index {
                        target: Box::new(expr),
                        key: Box::new(Expr::Str(field)),
                    };
                }
                Token::LBracket => {
                    self.next_tok();
                    let key = self.parse_expr()?;
                    self.expect(&Token::RBracket)?;
                    expr = Expr::Index {
                        target: Box::new(expr),
                        key: Box::new(key),
                    };
                }
                Token::Colon => {
                    self.next_tok();
                    let method = self.expect_ident()?;
                    let args = self.parse_call_args()?;
                    expr = Expr::MethodCall {
                        receiver: Box::new(expr),
                        method,
                        args,
                    };
                }
                Token::LParen | Token::LBrace | Token::Str(_) => {
                    let args = self.parse_call_args()?;
                    expr = Expr::Call {
                        callee: Box::new(expr),
                        args,
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_call_args(&mut self) -> Result<Vec<Expr>, RuntimeError> {
        match self.peek() {
            Token::LParen => {
                self.next_tok();
                let args = if *self.peek() == Token::RParen {
                    Vec::new()
                } else {
                    self.parse_expr_list()?
                };
                self.expect(&Token::RParen)?;
                Ok(args)
            }
            Token::LBrace => Ok(vec![self.parse_table_literal()?]),
            Token::Str(_) => {
                if let Token::Str(s) = self.next_tok() {
                    Ok(vec![Expr::Str(s)])
                } else {
                    unreachable!()
                }
            }
            other => Err(RuntimeError::LuaSyntax(format!(
                "expected call arguments, found {other:?}"
            ))),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, RuntimeError> {
        match self.peek().clone() {
            Token::Nil => {
                self.next_tok();
                Ok(Expr::Nil)
            }
            Token::True => {
                self.next_tok();
                Ok(Expr::Bool(true))
            }
            Token::False => {
                self.next_tok();
                Ok(Expr::Bool(false))
            }
            Token::Int(i) => {
                self.next_tok();
                Ok(Expr::Int(i))
            }
            Token::Float(f) => {
                self.next_tok();
                Ok(Expr::Float(f))
            }
            Token::Str(s) => {
                self.next_tok();
                Ok(Expr::Str(s))
            }
            Token::Ident(name) => {
                self.next_tok();
                Ok(Expr::Var(name))
            }
            Token::LParen => {
                self.next_tok();
                let inner = self.parse_expr()?;
                self.expect(&Token::RParen)?;
                Ok(inner)
            }
            Token::LBrace => self.parse_table_literal(),
            Token::Function => {
                self.next_tok();
                let (params, body) = self.parse_func_params_and_body(false)?;
                Ok(Expr::Func { params, body })
            }
            other => Err(RuntimeError::LuaSyntax(format!(
                "unexpected token {other:?} in expression"
            ))),
        }
    }

    fn parse_table_literal(&mut self) -> Result<Expr, RuntimeError> {
        self.expect(&Token::LBrace)?;
        let mut fields = Vec::new();
        while *self.peek() != Token::RBrace {
            if *self.peek() == Token::LBracket {
                self.next_tok();
                let k = self.parse_expr()?;
                self.expect(&Token::RBracket)?;
                self.expect(&Token::Eq)?;
                let v = self.parse_expr()?;
                fields.push(TableField::Indexed(k, v));
            } else if matches!(self.peek(), Token::Ident(_)) && *self.peek_at(1) == Token::Eq {
                let name = self.expect_ident()?;
                self.expect(&Token::Eq)?;
                let v = self.parse_expr()?;
                fields.push(TableField::Named(name, v));
            } else {
                let v = self.parse_expr()?;
                fields.push(TableField::Positional(v));
            }
            if matches!(self.peek(), Token::Comma | Token::Semi) {
                self.next_tok();
            } else {
                break;
            }
        }
        self.expect(&Token::RBrace)?;
        Ok(Expr::Table(fields))
    }
}

fn target_to_expr(target: AssignTarget) -> Expr {
    match target {
        AssignTarget::Var(name) => Expr::Var(name),
        AssignTarget::Index(t, k) => Expr::Index {
            target: Box::new(t),
            key: Box::new(k),
        },
    }
}

fn expr_to_assign_target(expr: Expr) -> Result<AssignTarget, RuntimeError> {
    match expr {
        Expr::Var(name) => Ok(AssignTarget::Var(name)),
        Expr::Index { target, key } => Ok(AssignTarget::Index(*target, *key)),
        _ => Err(RuntimeError::LuaSyntax(
            "invalid assignment target".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Evaluator & Sandboxed Host Bindings
// ---------------------------------------------------------------------------

enum Flow {
    None,
    Break,
    Return(Vec<LuaValue>),
}

/// Fuel-metered, capability-enforcing pure-Rust Lua sandbox VM.
pub struct LuaVm {
    plugin_id: PluginId,
    limits: SandboxLimits,
    globals: Arc<Mutex<Scope>>,
    fuel_remaining: u64,
    call_depth: usize,
    command_handlers: HashMap<String, LuaValue>,
    event_handlers: HashMap<String, Vec<LuaValue>>,
}

impl LuaVm {
    /// Creates a fresh sandboxed Lua VM populated ONLY with safe pure-Rust stdlib helpers
    /// and the `pawsh.*` host API table.
    pub fn new(plugin_id: PluginId, limits: SandboxLimits) -> Self {
        let limits = limits.clamped();
        let globals = Scope::new(None);
        {
            let mut g = globals.lock();
            for name in [
                "type", "tostring", "tonumber", "pairs", "ipairs", "next", "pcall", "error",
                "assert", "print",
            ] {
                g.vars.insert(name.to_string(), LuaValue::Builtin(name));
            }

            // `string` table
            let mut string_tbl = LuaTable::new();
            for (k, b) in [
                ("len", "string.len"),
                ("sub", "string.sub"),
                ("lower", "string.lower"),
                ("upper", "string.upper"),
                ("find", "string.find"),
                ("gsub", "string.gsub"),
                ("rep", "string.rep"),
                ("reverse", "string.reverse"),
                ("format", "string.format"),
                ("byte", "string.byte"),
                ("char", "string.char"),
                ("trim", "string.trim"),
            ] {
                let _ = string_tbl.set(LuaKey::Str(k.to_string()), LuaValue::Builtin(b), 64);
            }
            g.vars.insert(
                "string".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(string_tbl))),
            );

            // `table` table
            let mut table_tbl = LuaTable::new();
            for (k, b) in [
                ("insert", "table.insert"),
                ("remove", "table.remove"),
                ("concat", "table.concat"),
                ("sort", "table.sort"),
            ] {
                let _ = table_tbl.set(LuaKey::Str(k.to_string()), LuaValue::Builtin(b), 64);
            }
            g.vars.insert(
                "table".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(table_tbl))),
            );

            // `math` table
            let mut math_tbl = LuaTable::new();
            for (k, b) in [
                ("abs", "math.abs"),
                ("min", "math.min"),
                ("max", "math.max"),
                ("floor", "math.floor"),
                ("ceil", "math.ceil"),
                ("sqrt", "math.sqrt"),
            ] {
                let _ = math_tbl.set(LuaKey::Str(k.to_string()), LuaValue::Builtin(b), 64);
            }
            let _ = math_tbl.set(
                LuaKey::Str("pi".to_string()),
                LuaValue::Float(std::f64::consts::PI),
                64,
            );
            let _ = math_tbl.set(
                LuaKey::Str("huge".to_string()),
                LuaValue::Float(f64::INFINITY),
                64,
            );
            g.vars.insert(
                "math".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(math_tbl))),
            );

            // `json` table
            let mut json_tbl = LuaTable::new();
            let _ = json_tbl.set(
                LuaKey::Str("encode".to_string()),
                LuaValue::Builtin("json.encode"),
                64,
            );
            let _ = json_tbl.set(
                LuaKey::Str("decode".to_string()),
                LuaValue::Builtin("json.decode"),
                64,
            );
            g.vars.insert(
                "json".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(json_tbl))),
            );

            // `pawsh` host API table
            let mut pawsh_tbl = LuaTable::new();
            for (k, b) in [
                ("log", "pawsh.log"),
                ("register_command", "pawsh.register_command"),
                ("register_keybinding", "pawsh.register_keybinding"),
                ("set_status_segment", "pawsh.set_status_segment"),
                ("add_highlight_rule", "pawsh.add_highlight_rule"),
                ("on_session_event", "pawsh.on_session_event"),
                ("register_quick_connect", "pawsh.register_quick_connect"),
                ("define_setting", "pawsh.define_setting"),
                ("emit_toast", "pawsh.emit_toast"),
                ("i18n_locale", "pawsh.i18n_locale"),
                ("i18n_t", "pawsh.i18n_t"),
                ("i18n_register", "pawsh.i18n_register"),
            ] {
                let _ = pawsh_tbl.set(LuaKey::Str(k.to_string()), LuaValue::Builtin(b), 64);
            }
            g.vars.insert(
                "pawsh".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(pawsh_tbl))),
            );
        }

        Self {
            plugin_id,
            limits,
            globals,
            fuel_remaining: limits.max_fuel,
            call_depth: 0,
            command_handlers: HashMap::new(),
            event_handlers: HashMap::new(),
        }
    }

    pub const fn fuel_remaining(&self) -> u64 {
        self.fuel_remaining
    }

    /// Parses and evaluates a Lua plugin chunk inside the sandbox with fresh fuel budget.
    pub fn eval_chunk(
        &mut self,
        source: &str,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        let tokens = tokenize(source)?;
        let mut parser = Parser::new(tokens);
        let stmts = parser.parse_chunk()?;

        self.fuel_remaining = self.limits.max_fuel;
        self.call_depth = 0;
        let env = Arc::clone(&self.globals);
        match self.exec_block(&stmts, &env, bridge)? {
            Flow::Return(vals) => Ok(vals),
            Flow::None | Flow::Break => Ok(Vec::new()),
        }
    }

    /// Calls a global Lua function by name (if defined).
    pub fn call_global_if_exists(
        &mut self,
        name: &str,
        args: Vec<LuaValue>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Option<Vec<LuaValue>>, RuntimeError> {
        let func = self.globals.lock().vars.get(name).cloned();
        let Some(callee) = func else {
            return Ok(None);
        };
        if matches!(callee, LuaValue::Nil) {
            return Ok(None);
        }
        self.fuel_remaining = self.limits.max_fuel;
        self.call_depth = 0;
        Ok(Some(self.call_value(callee, args, bridge)?))
    }

    /// Invokes a command handler registered via `pawsh.register_command`.
    pub fn invoke_command(
        &mut self,
        command_id: &str,
        handler_name: Option<&str>,
        args_json: &str,
        bridge: &mut PluginHostBridge,
    ) -> Result<Option<String>, RuntimeError> {
        let arg_val = if args_json.trim().is_empty() {
            LuaValue::Nil
        } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(args_json) {
            LuaValue::from_json(&v, self.limits.max_table_entries)
                .map_err(RuntimeError::LuaRuntime)?
        } else {
            LuaValue::Str(args_json.to_string())
        };

        let handler =
            self.command_handlers.get(command_id).cloned().or_else(|| {
                handler_name.and_then(|name| self.globals.lock().vars.get(name).cloned())
            });

        let Some(callee) = handler else {
            return Ok(None);
        };
        self.fuel_remaining = self.limits.max_fuel;
        self.call_depth = 0;
        let results = self.call_value(callee, vec![arg_val], bridge)?;
        if let Some(first) = results.first()
            && !matches!(first, LuaValue::Nil)
        {
            return Ok(Some(first.to_json().to_string()));
        }
        Ok(bridge.take_result_json())
    }

    /// Dispatches a session event to all Lua handlers registered via `pawsh.on_session_event`.
    pub fn dispatch_session_event(
        &mut self,
        event_name: &str,
        payload_json: &serde_json::Value,
        bridge: &mut PluginHostBridge,
    ) -> Result<(), RuntimeError> {
        let key = event_name.trim().to_ascii_lowercase();
        let mut handlers = self.event_handlers.get(&key).cloned().unwrap_or_default();
        if let Some(wild) = self.event_handlers.get("*") {
            handlers.extend(wild.iter().cloned());
        }
        if handlers.is_empty() {
            return Ok(());
        }

        let arg = LuaValue::from_json(payload_json, self.limits.max_table_entries)
            .map_err(RuntimeError::LuaRuntime)?;

        for handler in handlers {
            let resolved = match handler {
                LuaValue::Str(fn_name) => self
                    .globals
                    .lock()
                    .vars
                    .get(&fn_name)
                    .cloned()
                    .ok_or_else(|| {
                        RuntimeError::LuaRuntime(format!(
                            "session event handler '{fn_name}' not found"
                        ))
                    })?,
                other => other,
            };
            self.fuel_remaining = self.limits.max_fuel;
            self.call_depth = 0;
            let _ = self.call_value(resolved, vec![arg.clone()], bridge)?;
        }
        Ok(())
    }

    fn consume_fuel(&mut self) -> Result<(), RuntimeError> {
        if self.fuel_remaining == 0 {
            return Err(RuntimeError::FuelExhausted {
                plugin_id: self.plugin_id.clone(),
                limit: self.limits.max_fuel,
            });
        }
        self.fuel_remaining -= 1;
        Ok(())
    }

    fn lookup_var(env: &Arc<Mutex<Scope>>, name: &str) -> LuaValue {
        let mut cur = Some(Arc::clone(env));
        while let Some(scope_arc) = cur {
            let next = {
                let guard = scope_arc.lock();
                if let Some(v) = guard.vars.get(name) {
                    return v.clone();
                }
                guard.parent.clone()
            };
            cur = next;
        }
        LuaValue::Nil
    }

    fn assign_var(&self, env: &Arc<Mutex<Scope>>, name: &str, val: LuaValue) {
        let mut cur = Some(Arc::clone(env));
        while let Some(scope_arc) = cur {
            let next = {
                let mut guard = scope_arc.lock();
                if guard.vars.contains_key(name) {
                    guard.vars.insert(name.to_string(), val);
                    return;
                }
                guard.parent.clone()
            };
            cur = next;
        }
        self.globals.lock().vars.insert(name.to_string(), val);
    }

    fn exec_block(
        &mut self,
        stmts: &[Stmt],
        env: &Arc<Mutex<Scope>>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Flow, RuntimeError> {
        let block_env = Scope::new(Some(Arc::clone(env)));
        for stmt in stmts {
            match self.exec_stmt(stmt, &block_env, bridge)? {
                Flow::None => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::None)
    }

    fn exec_stmt(
        &mut self,
        stmt: &Stmt,
        env: &Arc<Mutex<Scope>>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Flow, RuntimeError> {
        self.consume_fuel()?;
        match stmt {
            Stmt::Local { names, values } => {
                let mut evaluated = Vec::new();
                for (idx, expr) in values.iter().enumerate() {
                    let is_last = idx + 1 == values.len();
                    let mut vs = self.eval_expr_multi(expr, env, bridge)?;
                    if is_last {
                        evaluated.append(&mut vs);
                    } else {
                        evaluated.push(vs.into_iter().next().unwrap_or(LuaValue::Nil));
                    }
                }
                let mut guard = env.lock();
                for (i, name) in names.iter().enumerate() {
                    let v = evaluated.get(i).cloned().unwrap_or(LuaValue::Nil);
                    guard.vars.insert(name.clone(), v);
                }
                Ok(Flow::None)
            }
            Stmt::Assign { targets, values } => {
                let mut evaluated = Vec::new();
                for (idx, expr) in values.iter().enumerate() {
                    let is_last = idx + 1 == values.len();
                    let mut vs = self.eval_expr_multi(expr, env, bridge)?;
                    if is_last {
                        evaluated.append(&mut vs);
                    } else {
                        evaluated.push(vs.into_iter().next().unwrap_or(LuaValue::Nil));
                    }
                }
                for (i, target) in targets.iter().enumerate() {
                    let val = evaluated.get(i).cloned().unwrap_or(LuaValue::Nil);
                    match target {
                        AssignTarget::Var(name) => self.assign_var(env, name, val),
                        AssignTarget::Index(tbl_expr, key_expr) => {
                            let tbl = self.eval_expr(tbl_expr, env, bridge)?;
                            let key = self.eval_expr(key_expr, env, bridge)?;
                            let LuaValue::Table(t_arc) = tbl else {
                                return Err(RuntimeError::LuaRuntime(format!(
                                    "cannot index value of type {}",
                                    tbl.type_name()
                                )));
                            };
                            let k = key.to_key().map_err(RuntimeError::LuaRuntime)?;
                            t_arc
                                .lock()
                                .set(k, val, self.limits.max_table_entries)
                                .map_err(RuntimeError::LuaRuntime)?;
                        }
                    }
                }
                Ok(Flow::None)
            }
            Stmt::ExprCall(expr) => {
                let _ = self.eval_expr_multi(expr, env, bridge)?;
                Ok(Flow::None)
            }
            Stmt::DoBlock(body) => self.exec_block(body, env, bridge),
            Stmt::If {
                branches,
                else_body,
            } => {
                for (cond, body) in branches {
                    if self.eval_expr(cond, env, bridge)?.is_truthy() {
                        return self.exec_block(body, env, bridge);
                    }
                }
                self.exec_block(else_body, env, bridge)
            }
            Stmt::While { cond, body } => {
                while self.eval_expr(cond, env, bridge)?.is_truthy() {
                    self.consume_fuel()?;
                    match self.exec_block(body, env, bridge)? {
                        Flow::None => {}
                        Flow::Break => break,
                        ret @ Flow::Return(_) => return Ok(ret),
                    }
                }
                Ok(Flow::None)
            }
            Stmt::Repeat { body, cond } => {
                loop {
                    self.consume_fuel()?;
                    let iter_env = Scope::new(Some(Arc::clone(env)));
                    for s in body {
                        match self.exec_stmt(s, &iter_env, bridge)? {
                            Flow::None => {}
                            Flow::Break => return Ok(Flow::None),
                            ret @ Flow::Return(_) => return Ok(ret),
                        }
                    }
                    if self.eval_expr(cond, &iter_env, bridge)?.is_truthy() {
                        break;
                    }
                }
                Ok(Flow::None)
            }
            Stmt::ForNumeric {
                var,
                start,
                stop,
                step,
                body,
            } => {
                let start_v = self.eval_expr(start, env, bridge)?;
                let stop_v = self.eval_expr(stop, env, bridge)?;
                let step_v = match step {
                    Some(s) => self.eval_expr(s, env, bridge)?,
                    None => LuaValue::Int(1),
                };
                if let (Some(mut i), Some(limit), Some(inc)) =
                    (start_v.as_i64(), stop_v.as_i64(), step_v.as_i64())
                {
                    if inc == 0 {
                        return Err(RuntimeError::LuaRuntime(
                            "`for` step cannot be zero".to_string(),
                        ));
                    }
                    while (inc > 0 && i <= limit) || (inc < 0 && i >= limit) {
                        self.consume_fuel()?;
                        let loop_env = Scope::new(Some(Arc::clone(env)));
                        loop_env.lock().vars.insert(var.clone(), LuaValue::Int(i));
                        match self.exec_block(body, &loop_env, bridge)? {
                            Flow::None => {}
                            Flow::Break => break,
                            ret @ Flow::Return(_) => return Ok(ret),
                        }
                        i = i.saturating_add(inc);
                    }
                } else {
                    let mut i = start_v.as_f64().ok_or_else(|| {
                        RuntimeError::LuaRuntime("`for` start must be numeric".to_string())
                    })?;
                    let limit = stop_v.as_f64().ok_or_else(|| {
                        RuntimeError::LuaRuntime("`for` stop must be numeric".to_string())
                    })?;
                    let inc = step_v.as_f64().ok_or_else(|| {
                        RuntimeError::LuaRuntime("`for` step must be numeric".to_string())
                    })?;
                    if inc == 0.0 {
                        return Err(RuntimeError::LuaRuntime(
                            "`for` step cannot be zero".to_string(),
                        ));
                    }
                    while (inc > 0.0 && i <= limit) || (inc < 0.0 && i >= limit) {
                        self.consume_fuel()?;
                        let loop_env = Scope::new(Some(Arc::clone(env)));
                        loop_env.lock().vars.insert(var.clone(), LuaValue::Float(i));
                        match self.exec_block(body, &loop_env, bridge)? {
                            Flow::None => {}
                            Flow::Break => break,
                            ret @ Flow::Return(_) => return Ok(ret),
                        }
                        i += inc;
                    }
                }
                Ok(Flow::None)
            }
            Stmt::ForGeneric {
                vars,
                iter_expr,
                body,
            } => {
                let mut iter_vals = self.eval_expr_multi(iter_expr, env, bridge)?;
                let iter_fn = iter_vals.first().cloned().unwrap_or(LuaValue::Nil);
                let state = iter_vals.get(1).cloned().unwrap_or(LuaValue::Nil);
                let mut control = iter_vals.get(2).cloned().unwrap_or(LuaValue::Nil);
                iter_vals.clear();

                loop {
                    self.consume_fuel()?;
                    let step_res =
                        self.call_value(iter_fn.clone(), vec![state.clone(), control], bridge)?;
                    let first = step_res.first().cloned().unwrap_or(LuaValue::Nil);
                    if matches!(first, LuaValue::Nil) {
                        break;
                    }
                    control = first;
                    let loop_env = Scope::new(Some(Arc::clone(env)));
                    {
                        let mut guard = loop_env.lock();
                        for (idx, var_name) in vars.iter().enumerate() {
                            guard.vars.insert(
                                var_name.clone(),
                                step_res.get(idx).cloned().unwrap_or(LuaValue::Nil),
                            );
                        }
                    }
                    match self.exec_block(body, &loop_env, bridge)? {
                        Flow::None => {}
                        Flow::Break => break,
                        ret @ Flow::Return(_) => return Ok(ret),
                    }
                }
                Ok(Flow::None)
            }
            Stmt::Return(exprs) => {
                let mut out = Vec::new();
                for (idx, e) in exprs.iter().enumerate() {
                    let is_last = idx + 1 == exprs.len();
                    let mut vs = self.eval_expr_multi(e, env, bridge)?;
                    if is_last {
                        out.append(&mut vs);
                    } else {
                        out.push(vs.into_iter().next().unwrap_or(LuaValue::Nil));
                    }
                }
                Ok(Flow::Return(out))
            }
            Stmt::Break => Ok(Flow::Break),
        }
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        env: &Arc<Mutex<Scope>>,
        bridge: &mut PluginHostBridge,
    ) -> Result<LuaValue, RuntimeError> {
        Ok(self
            .eval_expr_multi(expr, env, bridge)?
            .into_iter()
            .next()
            .unwrap_or(LuaValue::Nil))
    }

    fn eval_expr_multi(
        &mut self,
        expr: &Expr,
        env: &Arc<Mutex<Scope>>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        self.consume_fuel()?;
        match expr {
            Expr::Nil => Ok(vec![LuaValue::Nil]),
            Expr::Bool(b) => Ok(vec![LuaValue::Bool(*b)]),
            Expr::Int(i) => Ok(vec![LuaValue::Int(*i)]),
            Expr::Float(f) => Ok(vec![LuaValue::Float(*f)]),
            Expr::Str(s) => Ok(vec![LuaValue::Str(s.clone())]),
            Expr::Var(name) => Ok(vec![Self::lookup_var(env, name)]),
            Expr::Func { params, body } => Ok(vec![LuaValue::Closure(Arc::new(LuaClosure {
                params: params.clone(),
                body: body.clone(),
                env: Arc::clone(env),
            }))]),
            Expr::Table(fields) => {
                let mut tbl = LuaTable::new();
                let mut next_idx = 1i64;
                for field in fields {
                    match field {
                        TableField::Indexed(k_expr, v_expr) => {
                            let k = self.eval_expr(k_expr, env, bridge)?;
                            let v = self.eval_expr(v_expr, env, bridge)?;
                            let key = k.to_key().map_err(RuntimeError::LuaRuntime)?;
                            tbl.set(key, v, self.limits.max_table_entries)
                                .map_err(RuntimeError::LuaRuntime)?;
                        }
                        TableField::Named(name, v_expr) => {
                            let v = self.eval_expr(v_expr, env, bridge)?;
                            tbl.set(LuaKey::Str(name.clone()), v, self.limits.max_table_entries)
                                .map_err(RuntimeError::LuaRuntime)?;
                        }
                        TableField::Positional(v_expr) => {
                            let v = self.eval_expr(v_expr, env, bridge)?;
                            tbl.set(LuaKey::Int(next_idx), v, self.limits.max_table_entries)
                                .map_err(RuntimeError::LuaRuntime)?;
                            next_idx += 1;
                        }
                    }
                }
                Ok(vec![LuaValue::Table(Arc::new(Mutex::new(tbl)))])
            }
            Expr::Unary { op, expr } => {
                let v = self.eval_expr(expr, env, bridge)?;
                let res = match op {
                    UnaryOp::Not => LuaValue::Bool(!v.is_truthy()),
                    UnaryOp::Neg => match v {
                        LuaValue::Int(i) => LuaValue::Int(i.wrapping_neg()),
                        LuaValue::Float(f) => LuaValue::Float(-f),
                        _ => {
                            let f = v.as_f64().ok_or_else(|| {
                                RuntimeError::LuaRuntime(format!("cannot negate {}", v.type_name()))
                            })?;
                            LuaValue::Float(-f)
                        }
                    },
                    UnaryOp::Len => match v {
                        LuaValue::Str(s) => LuaValue::Int(usize_to_lua_i64(s.len())),
                        LuaValue::Table(t) => LuaValue::Int(usize_to_lua_i64(t.lock().seq_len())),
                        other => {
                            return Err(RuntimeError::LuaRuntime(format!(
                                "cannot get length of {}",
                                other.type_name()
                            )));
                        }
                    },
                };
                Ok(vec![res])
            }
            Expr::Binary { op, left, right } => match op {
                BinaryOp::And => {
                    let lv = self.eval_expr(left, env, bridge)?;
                    if lv.is_truthy() {
                        Ok(vec![self.eval_expr(right, env, bridge)?])
                    } else {
                        Ok(vec![lv])
                    }
                }
                BinaryOp::Or => {
                    let lv = self.eval_expr(left, env, bridge)?;
                    if lv.is_truthy() {
                        Ok(vec![lv])
                    } else {
                        Ok(vec![self.eval_expr(right, env, bridge)?])
                    }
                }
                _ => {
                    let lv = self.eval_expr(left, env, bridge)?;
                    let rv = self.eval_expr(right, env, bridge)?;
                    let out = self.eval_binary(*op, &lv, &rv)?;
                    Ok(vec![out])
                }
            },
            Expr::Index { target, key } => {
                let tv = self.eval_expr(target, env, bridge)?;
                let kv = self.eval_expr(key, env, bridge)?;
                match tv {
                    LuaValue::Table(t) => {
                        let k = kv.to_key().map_err(RuntimeError::LuaRuntime)?;
                        Ok(vec![t.lock().get(&k)])
                    }
                    LuaValue::Str(_) => {
                        if let LuaValue::Str(method_name) = kv {
                            // Allow string method lookup `s:upper()` / `s.upper`.
                            let string_tbl = Self::lookup_var(env, "string");
                            if let LuaValue::Table(st) = string_tbl {
                                return Ok(vec![st.lock().get_str(&method_name)]);
                            }
                        }
                        Ok(vec![LuaValue::Nil])
                    }
                    other => Err(RuntimeError::LuaRuntime(format!(
                        "attempt to index a {} value",
                        other.type_name()
                    ))),
                }
            }
            Expr::Call { callee, args } => {
                let fn_val = self.eval_expr(callee, env, bridge)?;
                let mut eval_args = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    if i + 1 == args.len() {
                        eval_args.extend(self.eval_expr_multi(a, env, bridge)?);
                    } else {
                        eval_args.push(self.eval_expr(a, env, bridge)?);
                    }
                }
                self.call_value(fn_val, eval_args, bridge)
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
            } => {
                let recv = self.eval_expr(receiver, env, bridge)?;
                let fn_val = match &recv {
                    LuaValue::Table(t) => t.lock().get_str(method),
                    LuaValue::Str(_) => {
                        let string_tbl = Self::lookup_var(env, "string");
                        match string_tbl {
                            LuaValue::Table(st) => st.lock().get_str(method),
                            _ => LuaValue::Nil,
                        }
                    }
                    other => {
                        return Err(RuntimeError::LuaRuntime(format!(
                            "attempt to call method '{method}' on {}",
                            other.type_name()
                        )));
                    }
                };
                let mut eval_args = Vec::with_capacity(args.len() + 1);
                eval_args.push(recv);
                for (i, a) in args.iter().enumerate() {
                    if i + 1 == args.len() {
                        eval_args.extend(self.eval_expr_multi(a, env, bridge)?);
                    } else {
                        eval_args.push(self.eval_expr(a, env, bridge)?);
                    }
                }
                self.call_value(fn_val, eval_args, bridge)
            }
        }
    }

    fn eval_binary(
        &self,
        op: BinaryOp,
        lv: &LuaValue,
        rv: &LuaValue,
    ) -> Result<LuaValue, RuntimeError> {
        match op {
            BinaryOp::Eq => Ok(LuaValue::Bool(lv.lua_eq(rv))),
            BinaryOp::Ne => Ok(LuaValue::Bool(!lv.lua_eq(rv))),
            BinaryOp::Concat => {
                let ls = lv.to_lua_string();
                let rs = rv.to_lua_string();
                if ls.len().saturating_add(rs.len()) > self.limits.max_string_bytes {
                    return Err(RuntimeError::LuaRuntime(
                        "string concatenation exceeded sandbox string byte limit".to_string(),
                    ));
                }
                Ok(LuaValue::Str(format!("{ls}{rs}")))
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                if let (LuaValue::Str(a), LuaValue::Str(b)) = (lv, rv) {
                    let res = match op {
                        BinaryOp::Lt => a < b,
                        BinaryOp::Le => a <= b,
                        BinaryOp::Gt => a > b,
                        BinaryOp::Ge => a >= b,
                        _ => unreachable!(),
                    };
                    return Ok(LuaValue::Bool(res));
                }
                let a = lv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("comparison requires numbers".to_string())
                })?;
                let b = rv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("comparison requires numbers".to_string())
                })?;
                let res = match op {
                    BinaryOp::Lt => a < b,
                    BinaryOp::Le => a <= b,
                    BinaryOp::Gt => a > b,
                    BinaryOp::Ge => a >= b,
                    _ => unreachable!(),
                };
                Ok(LuaValue::Bool(res))
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Mod | BinaryOp::FloorDiv => {
                if let (LuaValue::Int(a), LuaValue::Int(b)) = (lv, rv) {
                    let out = match op {
                        BinaryOp::Add => a.wrapping_add(*b),
                        BinaryOp::Sub => a.wrapping_sub(*b),
                        BinaryOp::Mul => a.wrapping_mul(*b),
                        BinaryOp::Mod => {
                            if *b == 0 {
                                return Err(RuntimeError::LuaRuntime("modulo by zero".to_string()));
                            }
                            a.rem_euclid(*b)
                        }
                        BinaryOp::FloorDiv => {
                            if *b == 0 {
                                return Err(RuntimeError::LuaRuntime("divide by zero".to_string()));
                            }
                            a.div_euclid(*b)
                        }
                        _ => unreachable!(),
                    };
                    return Ok(LuaValue::Int(out));
                }
                let a = lv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("arithmetic requires numbers".to_string())
                })?;
                let b = rv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("arithmetic requires numbers".to_string())
                })?;
                let out = match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Sub => a - b,
                    BinaryOp::Mul => a * b,
                    BinaryOp::Mod => a - (a / b).floor() * b,
                    BinaryOp::FloorDiv => (a / b).floor(),
                    _ => unreachable!(),
                };
                Ok(LuaValue::Float(out))
            }
            BinaryOp::Div | BinaryOp::Pow => {
                let a = lv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("arithmetic requires numbers".to_string())
                })?;
                let b = rv.as_f64().ok_or_else(|| {
                    RuntimeError::LuaRuntime("arithmetic requires numbers".to_string())
                })?;
                let out = match op {
                    BinaryOp::Div => a / b,
                    BinaryOp::Pow => a.powf(b),
                    _ => unreachable!(),
                };
                Ok(LuaValue::Float(out))
            }
            BinaryOp::And | BinaryOp::Or => unreachable!(),
        }
    }

    fn call_value(
        &mut self,
        callee: LuaValue,
        args: Vec<LuaValue>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        if self.call_depth >= self.limits.max_call_depth {
            return Err(RuntimeError::CallDepthExceeded {
                plugin_id: self.plugin_id.clone(),
                limit: self.limits.max_call_depth,
            });
        }
        self.call_depth += 1;
        let result = match callee {
            LuaValue::Closure(cl) => {
                let call_env = Scope::new(Some(Arc::clone(&cl.env)));
                {
                    let mut guard = call_env.lock();
                    for (idx, param) in cl.params.iter().enumerate() {
                        guard.vars.insert(
                            param.clone(),
                            args.get(idx).cloned().unwrap_or(LuaValue::Nil),
                        );
                    }
                }
                match self.exec_block(&cl.body, &call_env, bridge)? {
                    Flow::Return(vals) => Ok(vals),
                    Flow::None | Flow::Break => Ok(Vec::new()),
                }
            }
            LuaValue::Builtin(name) => self.call_builtin(name, args, bridge),
            other => Err(RuntimeError::LuaRuntime(format!(
                "attempt to call a {} value",
                other.type_name()
            ))),
        };
        self.call_depth -= 1;
        result
    }

    fn call_builtin(
        &mut self,
        name: &'static str,
        args: Vec<LuaValue>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        self.consume_fuel()?;
        match name {
            "type" => {
                let ty = args.first().map_or("nil", LuaValue::type_name);
                Ok(vec![LuaValue::Str(ty.to_string())])
            }
            "tostring" => {
                let s = args
                    .first()
                    .map_or_else(|| "nil".to_string(), LuaValue::to_lua_string);
                Ok(vec![LuaValue::Str(s)])
            }
            "tonumber" => {
                let v = match args.first() {
                    Some(LuaValue::Int(i)) => LuaValue::Int(*i),
                    Some(LuaValue::Float(f)) => LuaValue::Float(*f),
                    Some(LuaValue::Str(s)) => {
                        let trimmed = s.trim();
                        if let Ok(i) = trimmed.parse::<i64>() {
                            LuaValue::Int(i)
                        } else if let Ok(f) = trimmed.parse::<f64>() {
                            LuaValue::Float(f)
                        } else {
                            LuaValue::Nil
                        }
                    }
                    _ => LuaValue::Nil,
                };
                Ok(vec![v])
            }
            "pairs" => {
                let Some(tbl @ LuaValue::Table(_)) = args.first().cloned() else {
                    return Err(RuntimeError::LuaRuntime(
                        "pairs() expects a table".to_string(),
                    ));
                };
                Ok(vec![LuaValue::Builtin("next"), tbl, LuaValue::Nil])
            }
            "next" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::LuaRuntime(
                        "next() expects a table".to_string(),
                    ));
                };
                let pairs = t.lock().pairs();
                let prev = args.get(1).cloned().unwrap_or(LuaValue::Nil);
                if matches!(prev, LuaValue::Nil) {
                    if let Some((k, v)) = pairs.into_iter().next() {
                        return Ok(vec![k, v]);
                    }
                    return Ok(vec![LuaValue::Nil]);
                }
                let mut iter = pairs.into_iter();
                while let Some((k, _)) = iter.next() {
                    if k.lua_eq(&prev) {
                        if let Some((nk, nv)) = iter.next() {
                            return Ok(vec![nk, nv]);
                        }
                        return Ok(vec![LuaValue::Nil]);
                    }
                }
                Ok(vec![LuaValue::Nil])
            }
            "ipairs" => {
                let Some(tbl @ LuaValue::Table(_)) = args.first().cloned() else {
                    return Err(RuntimeError::LuaRuntime(
                        "ipairs() expects a table".to_string(),
                    ));
                };
                Ok(vec![
                    LuaValue::Builtin("__ipairs_next"),
                    tbl,
                    LuaValue::Int(0),
                ])
            }
            "__ipairs_next" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Ok(vec![LuaValue::Nil]);
                };
                let idx = args.get(1).and_then(LuaValue::as_i64).unwrap_or(0) + 1;
                let val = t.lock().get(&LuaKey::Int(idx));
                if matches!(val, LuaValue::Nil) {
                    Ok(vec![LuaValue::Nil])
                } else {
                    Ok(vec![LuaValue::Int(idx), val])
                }
            }
            "pcall" => {
                let Some(callee) = args.first().cloned() else {
                    return Err(RuntimeError::LuaRuntime(
                        "pcall() requires a function".to_string(),
                    ));
                };
                let rest = args.into_iter().skip(1).collect();
                match self.call_value(callee, rest, bridge) {
                    Ok(mut vals) => {
                        let mut out = vec![LuaValue::Bool(true)];
                        out.append(&mut vals);
                        Ok(out)
                    }
                    // Never swallow fuel/capability errors inside pcall!
                    Err(
                        err @ (RuntimeError::FuelExhausted { .. }
                        | RuntimeError::CapabilityDenied { .. }),
                    ) => Err(err),
                    Err(err) => Ok(vec![LuaValue::Bool(false), LuaValue::Str(err.to_string())]),
                }
            }
            "error" => {
                let msg = args
                    .first()
                    .map_or_else(|| "error".to_string(), LuaValue::to_lua_string);
                Err(RuntimeError::LuaRuntime(msg))
            }
            "assert" => {
                let cond = args.first().is_some_and(LuaValue::is_truthy);
                if cond {
                    Ok(args)
                } else {
                    let msg = args
                        .get(1)
                        .map_or_else(|| "assertion failed!".to_string(), LuaValue::to_lua_string);
                    Err(RuntimeError::LuaRuntime(msg))
                }
            }
            "print" => {
                let joined: Vec<String> = args.iter().map(LuaValue::to_lua_string).collect();
                bridge.log("info", joined.join("\t"));
                Ok(Vec::new())
            }

            // `string.*` helpers
            "string.len" => {
                let s = arg_str(&args, 0)?;
                Ok(vec![LuaValue::Int(usize_to_lua_i64(s.len()))])
            }
            "string.lower" => Ok(vec![LuaValue::Str(arg_str(&args, 0)?.to_lowercase())]),
            "string.upper" => Ok(vec![LuaValue::Str(arg_str(&args, 0)?.to_uppercase())]),
            "string.reverse" => Ok(vec![LuaValue::Str(
                arg_str(&args, 0)?.chars().rev().collect(),
            )]),
            "string.trim" => Ok(vec![LuaValue::Str(arg_str(&args, 0)?.trim().to_string())]),
            "string.rep" => {
                let s = arg_str(&args, 0)?;
                let raw_n = args.get(1).and_then(LuaValue::as_i64).unwrap_or(0);
                let n = if raw_n <= 0 {
                    0
                } else {
                    usize::try_from(raw_n).unwrap_or(usize::MAX)
                };
                let sep = args.get(2).and_then(LuaValue::as_str).unwrap_or("");
                if s.len().saturating_add(sep.len()).saturating_mul(n)
                    > self.limits.max_string_bytes
                {
                    return Err(RuntimeError::LuaRuntime(
                        "string.rep exceeded sandbox string limit".to_string(),
                    ));
                }
                let parts: Vec<&str> = std::iter::repeat_n(s.as_str(), n).collect();
                Ok(vec![LuaValue::Str(parts.join(sep))])
            }
            "string.sub" => {
                let s = arg_str(&args, 0)?;
                let bytes = s.as_bytes();
                let len = usize_to_lua_i64(bytes.len());
                let start_i = args.get(1).and_then(LuaValue::as_i64).unwrap_or(1);
                let end_i = args.get(2).and_then(LuaValue::as_i64).unwrap_or(len);
                let norm = |idx: i64| -> i64 { if idx < 0 { len + idx + 1 } else { idx } };
                let s_idx = norm(start_i).max(1);
                let e_idx = norm(end_i).min(len);
                if s_idx > e_idx || len == 0 {
                    Ok(vec![LuaValue::Str(String::new())])
                } else {
                    let start = usize::try_from(s_idx - 1).unwrap_or(0);
                    let end = usize::try_from(e_idx).unwrap_or(bytes.len());
                    let sub = String::from_utf8_lossy(&bytes[start..end]).into_owned();
                    Ok(vec![LuaValue::Str(sub)])
                }
            }
            "string.find" => {
                let haystack = arg_str(&args, 0)?;
                let needle = arg_str(&args, 1)?;
                let init = args.get(2).and_then(LuaValue::as_i64).unwrap_or(1);
                let start_byte = if init <= 1 {
                    0usize
                } else {
                    usize::try_from(init - 1)
                        .unwrap_or(haystack.len())
                        .min(haystack.len())
                };
                if let Some(pos) = haystack[start_byte..].find(&needle) {
                    let abs_start = start_byte + pos + 1;
                    let abs_end = abs_start + needle.len().saturating_sub(1);
                    Ok(vec![
                        LuaValue::Int(usize_to_lua_i64(abs_start)),
                        LuaValue::Int(usize_to_lua_i64(abs_end)),
                    ])
                } else {
                    Ok(vec![LuaValue::Nil])
                }
            }
            "string.gsub" => {
                let s = arg_str(&args, 0)?;
                let pat = arg_str(&args, 1)?;
                let repl = arg_str(&args, 2)?;
                let count = s.matches(&pat).count();
                let replaced = s.replace(&pat, &repl);
                Ok(vec![
                    LuaValue::Str(replaced),
                    LuaValue::Int(usize_to_lua_i64(count)),
                ])
            }
            "string.format" => {
                let fmt_str = arg_str(&args, 0)?;
                let formatted = simple_lua_format(&fmt_str, &args[1..]);
                Ok(vec![LuaValue::Str(formatted)])
            }
            "string.byte" => {
                let s = arg_str(&args, 0)?;
                let idx = args.get(1).and_then(LuaValue::as_i64).unwrap_or(1);
                if let Some(byte) = idx
                    .checked_sub(1)
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|pos| s.as_bytes().get(pos).copied())
                {
                    Ok(vec![LuaValue::Int(i64::from(byte))])
                } else {
                    Ok(vec![LuaValue::Nil])
                }
            }
            "string.char" => {
                let mut out = Vec::with_capacity(args.len());
                for a in &args {
                    let b = a.as_i64().ok_or_else(|| {
                        RuntimeError::LuaRuntime("string.char expects integers".to_string())
                    })?;
                    out.push(u8::try_from(b & 0xFF).unwrap_or(0));
                }
                Ok(vec![LuaValue::Str(
                    String::from_utf8_lossy(&out).into_owned(),
                )])
            }

            // `table.*` helpers
            "table.insert" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::LuaRuntime(
                        "table.insert expects a table".to_string(),
                    ));
                };
                let mut guard = t.lock();
                let n = usize_to_lua_i64(guard.seq_len());
                if args.len() == 2 {
                    guard
                        .set(
                            LuaKey::Int(n + 1),
                            args[1].clone(),
                            self.limits.max_table_entries,
                        )
                        .map_err(RuntimeError::LuaRuntime)?;
                } else if args.len() >= 3 {
                    let pos = args[1]
                        .as_i64()
                        .ok_or_else(|| {
                            RuntimeError::LuaRuntime(
                                "table.insert index must be integer".to_string(),
                            )
                        })?
                        .clamp(1, n + 1);
                    for i in (pos..=n).rev() {
                        let prev = guard.get(&LuaKey::Int(i));
                        guard
                            .set(LuaKey::Int(i + 1), prev, self.limits.max_table_entries)
                            .map_err(RuntimeError::LuaRuntime)?;
                    }
                    guard
                        .set(
                            LuaKey::Int(pos),
                            args[2].clone(),
                            self.limits.max_table_entries,
                        )
                        .map_err(RuntimeError::LuaRuntime)?;
                }
                Ok(Vec::new())
            }
            "table.remove" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::LuaRuntime(
                        "table.remove expects a table".to_string(),
                    ));
                };
                let mut guard = t.lock();
                let n = usize_to_lua_i64(guard.seq_len());
                if n == 0 {
                    return Ok(vec![LuaValue::Nil]);
                }
                let pos = args
                    .get(1)
                    .and_then(LuaValue::as_i64)
                    .unwrap_or(n)
                    .clamp(1, n);
                let removed = guard.get(&LuaKey::Int(pos));
                for i in pos..n {
                    let next = guard.get(&LuaKey::Int(i + 1));
                    let _ = guard.set(LuaKey::Int(i), next, self.limits.max_table_entries);
                }
                let _ = guard.set(LuaKey::Int(n), LuaValue::Nil, self.limits.max_table_entries);
                Ok(vec![removed])
            }
            "table.concat" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::LuaRuntime(
                        "table.concat expects a table".to_string(),
                    ));
                };
                let sep = args.get(1).and_then(LuaValue::as_str).unwrap_or("");
                let items: Vec<String> = t
                    .lock()
                    .ipairs()
                    .into_iter()
                    .map(|(_, v)| v.to_lua_string())
                    .collect();
                Ok(vec![LuaValue::Str(items.join(sep))])
            }
            "table.sort" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::LuaRuntime(
                        "table.sort expects a table".to_string(),
                    ));
                };
                let mut guard = t.lock();
                let mut vals: Vec<LuaValue> = guard.ipairs().into_iter().map(|(_, v)| v).collect();
                vals.sort_by(|a, b| match (a.as_f64(), b.as_f64()) {
                    (Some(x), Some(y)) => x.total_cmp(&y),
                    _ => a.to_lua_string().cmp(&b.to_lua_string()),
                });
                for (idx, val) in vals.into_iter().enumerate() {
                    let _ = guard.set(
                        LuaKey::Int(usize_to_lua_i64(idx + 1)),
                        val,
                        self.limits.max_table_entries,
                    );
                }
                Ok(Vec::new())
            }

            // `math.*` helpers
            "math.abs" => match args.first() {
                Some(LuaValue::Int(i)) => Ok(vec![LuaValue::Int(i.wrapping_abs())]),
                Some(v) => Ok(vec![LuaValue::Float(v.as_f64().unwrap_or(0.0).abs())]),
                None => Ok(vec![LuaValue::Int(0)]),
            },
            "math.floor" => Ok(vec![LuaValue::Int(lua_f64_to_i64(
                args.first()
                    .and_then(LuaValue::as_f64)
                    .unwrap_or(0.0)
                    .floor(),
            ))]),
            "math.ceil" => Ok(vec![LuaValue::Int(lua_f64_to_i64(
                args.first()
                    .and_then(LuaValue::as_f64)
                    .unwrap_or(0.0)
                    .ceil(),
            ))]),
            "math.sqrt" => Ok(vec![LuaValue::Float(
                args.first()
                    .and_then(LuaValue::as_f64)
                    .unwrap_or(0.0)
                    .sqrt(),
            )]),
            "math.min" => {
                let mut best = args.first().and_then(LuaValue::as_f64).ok_or_else(|| {
                    RuntimeError::LuaRuntime("math.min expects numbers".to_string())
                })?;
                for a in args.iter().skip(1) {
                    if let Some(v) = a.as_f64()
                        && v < best
                    {
                        best = v;
                    }
                }
                Ok(vec![LuaValue::Float(best)])
            }
            "math.max" => {
                let mut best = args.first().and_then(LuaValue::as_f64).ok_or_else(|| {
                    RuntimeError::LuaRuntime("math.max expects numbers".to_string())
                })?;
                for a in args.iter().skip(1) {
                    if let Some(v) = a.as_f64()
                        && v > best
                    {
                        best = v;
                    }
                }
                Ok(vec![LuaValue::Float(best)])
            }

            // `json.*` helpers
            "json.encode" => {
                let v = args
                    .first()
                    .map_or(serde_json::Value::Null, LuaValue::to_json);
                Ok(vec![LuaValue::Str(v.to_string())])
            }
            "json.decode" => {
                let raw = arg_str(&args, 0)?;
                let parsed: serde_json::Value = serde_json::from_str(&raw)
                    .map_err(|e| RuntimeError::LuaRuntime(format!("json.decode failed: {e}")))?;
                let lv = LuaValue::from_json(&parsed, self.limits.max_table_entries)
                    .map_err(RuntimeError::LuaRuntime)?;
                Ok(vec![lv])
            }

            // `pawsh.*` sandboxed host APIs (strict capability checks inside `bridge`)
            "pawsh.log" => {
                if args.len() >= 2 {
                    let level = args[0].to_lua_string();
                    let msg = args[1].to_lua_string();
                    bridge.log(&level, msg);
                } else if let Some(first) = args.first() {
                    bridge.log("info", first.to_lua_string());
                }
                Ok(Vec::new())
            }
            "pawsh.register_command" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.register_command expects a table".to_string(),
                    ));
                };
                let (reg, handler_val) = {
                    let g = t.lock();
                    let id = tbl_req_str(&g, "id", "pawsh.register_command")?;
                    let title = tbl_req_str(&g, "title", "pawsh.register_command")?;
                    let description = tbl_opt_str(&g, "description").unwrap_or_default();
                    let category =
                        tbl_opt_str(&g, "category").unwrap_or_else(|| "External".to_string());
                    let icon_path = tbl_opt_str(&g, "icon_path");
                    let handler_raw = g.get_str("handler");
                    let handler_name = match &handler_raw {
                        LuaValue::Str(s) => Some(s.clone()),
                        LuaValue::Closure(_) => Some(format!("__lua_cmd:{id}")),
                        _ => None,
                    };
                    (
                        ExternalCommandRegistration {
                            id,
                            title,
                            description,
                            category,
                            icon_path,
                            handler: handler_name,
                        },
                        handler_raw,
                    )
                };
                let cmd_id = reg.id.clone();
                bridge.register_command(reg)?;
                if matches!(handler_val, LuaValue::Closure(_)) {
                    self.command_handlers.insert(cmd_id, handler_val);
                }
                Ok(Vec::new())
            }
            "pawsh.register_keybinding" => {
                let reg = match args.first() {
                    Some(LuaValue::Table(t)) => {
                        let g = t.lock();
                        ExternalKeybindingRegistration {
                            command_id: tbl_req_str(&g, "command_id", "pawsh.register_keybinding")?,
                            macos: tbl_opt_str(&g, "macos"),
                            other: tbl_opt_str(&g, "other"),
                            context: tbl_opt_str(&g, "context"),
                        }
                    }
                    Some(LuaValue::Str(cmd_id)) => ExternalKeybindingRegistration {
                        command_id: cmd_id.clone(),
                        macos: args
                            .get(1)
                            .and_then(LuaValue::as_str)
                            .map(ToString::to_string),
                        other: args
                            .get(2)
                            .and_then(LuaValue::as_str)
                            .map(ToString::to_string),
                        context: args
                            .get(3)
                            .and_then(LuaValue::as_str)
                            .map(ToString::to_string),
                    },
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.register_keybinding expects a table or (command_id, macos, other)"
                                .to_string(),
                        ));
                    }
                };
                bridge.register_keybinding(reg)?;
                Ok(Vec::new())
            }
            "pawsh.set_status_segment" => {
                match args.first() {
                    Some(LuaValue::Table(t)) => {
                        let g = t.lock();
                        let id = tbl_req_str(&g, "id", "pawsh.set_status_segment")?;
                        let text = tbl_opt_str(&g, "text").unwrap_or_default();
                        let align = tbl_opt_str(&g, "align")
                            .as_deref()
                            .map_or(ExternalStatusAlign::Left, ExternalStatusAlign::parse);
                        let tone = tbl_opt_str(&g, "tone")
                            .as_deref()
                            .map_or(ExternalTone::Neutral, ExternalTone::parse);
                        let tooltip = tbl_opt_str(&g, "tooltip");
                        bridge.set_status_segment(&id, text, align, tone, tooltip)?;
                    }
                    Some(LuaValue::Str(id)) => {
                        let text = args
                            .get(1)
                            .map_or_else(String::new, LuaValue::to_lua_string);
                        let (align, tone, tooltip) = match args.get(2) {
                            Some(LuaValue::Table(opts)) => {
                                let g = opts.lock();
                                (
                                    tbl_opt_str(&g, "align").as_deref().map_or(
                                        ExternalStatusAlign::Left,
                                        ExternalStatusAlign::parse,
                                    ),
                                    tbl_opt_str(&g, "tone")
                                        .as_deref()
                                        .map_or(ExternalTone::Neutral, ExternalTone::parse),
                                    tbl_opt_str(&g, "tooltip"),
                                )
                            }
                            _ => (ExternalStatusAlign::Left, ExternalTone::Neutral, None),
                        };
                        bridge.set_status_segment(id, text, align, tone, tooltip)?;
                    }
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.set_status_segment expects a table or (id, text, [opts])"
                                .to_string(),
                        ));
                    }
                }
                Ok(Vec::new())
            }
            "pawsh.add_highlight_rule" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.add_highlight_rule expects a table".to_string(),
                    ));
                };
                let g = t.lock();
                let id = tbl_req_str(&g, "id", "pawsh.add_highlight_rule")?;
                let pattern = tbl_req_str(&g, "pattern", "pawsh.add_highlight_rule")?;
                let is_regex = g.get_str("is_regex").is_truthy();
                let case_insensitive = g.get_str("case_insensitive").is_truthy();
                let fg = tbl_opt_str(&g, "fg");
                let bg = tbl_opt_str(&g, "bg");
                let bold = g.get_str("bold").is_truthy();
                let italic = g.get_str("italic").is_truthy();
                let underline = g.get_str("underline").is_truthy();
                let priority = g.get_str("priority").as_i64().map_or(50u16, |v| {
                    u16::try_from(v.clamp(0, i64::from(u16::MAX))).unwrap_or(u16::MAX)
                });
                bridge.add_highlight_rule(
                    &id,
                    pattern,
                    is_regex,
                    case_insensitive,
                    fg.as_deref(),
                    bg.as_deref(),
                    bold,
                    italic,
                    underline,
                    priority,
                )?;
                Ok(Vec::new())
            }
            "pawsh.on_session_event" => {
                let event_name = arg_str(&args, 0)?;
                let handler_val = args.get(1).cloned().ok_or_else(|| {
                    RuntimeError::InvalidArgument(
                        "pawsh.on_session_event requires (event_name, handler)".to_string(),
                    )
                })?;
                let handler_label = match &handler_val {
                    LuaValue::Str(s) => s.clone(),
                    LuaValue::Closure(_) => format!("__lua_event:{event_name}"),
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.on_session_event handler must be a function or function name"
                                .to_string(),
                        ));
                    }
                };
                bridge.on_session_event(&event_name, handler_label)?;
                self.event_handlers
                    .entry(event_name.trim().to_ascii_lowercase())
                    .or_default()
                    .push(handler_val);
                Ok(Vec::new())
            }
            "pawsh.register_quick_connect" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.register_quick_connect expects a table".to_string(),
                    ));
                };
                let g = t.lock();
                let id = tbl_req_str(&g, "id", "pawsh.register_quick_connect")?;
                let title = tbl_req_str(&g, "title", "pawsh.register_quick_connect")?;
                let subtitle = tbl_opt_str(&g, "subtitle").unwrap_or_default();
                let transport_id =
                    tbl_opt_str(&g, "transport_id").unwrap_or_else(|| "local".to_string());
                let badge = tbl_opt_str(&g, "badge");
                let payload = g.get_str("payload").to_json();
                bridge.register_quick_connect(
                    &id,
                    title,
                    subtitle,
                    transport_id,
                    badge,
                    payload,
                )?;
                Ok(Vec::new())
            }
            "pawsh.define_setting" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.define_setting expects a table".to_string(),
                    ));
                };
                let g = t.lock();
                let key = tbl_req_str(&g, "key", "pawsh.define_setting")?;
                let label = tbl_req_str(&g, "label", "pawsh.define_setting")?;
                let description = tbl_opt_str(&g, "description").unwrap_or_default();
                let kind = tbl_opt_str(&g, "type")
                    .or_else(|| tbl_opt_str(&g, "kind"))
                    .as_deref()
                    .map_or(ExternalSettingKind::String, ExternalSettingKind::parse);
                let default_value = g.get_str("default").to_json();
                let options = match g.get_str("options") {
                    LuaValue::Table(opts) => opts
                        .lock()
                        .ipairs()
                        .into_iter()
                        .map(|(_, v)| v.to_lua_string())
                        .collect(),
                    _ => Vec::new(),
                };
                bridge.define_setting(&key, label, description, kind, default_value, options)?;
                Ok(Vec::new())
            }
            "pawsh.emit_toast" => {
                match args.first() {
                    Some(LuaValue::Table(t)) => {
                        let g = t.lock();
                        let message = tbl_req_str(&g, "message", "pawsh.emit_toast")?;
                        let title = tbl_opt_str(&g, "title");
                        let tone = tbl_opt_str(&g, "tone")
                            .or_else(|| tbl_opt_str(&g, "level"))
                            .as_deref()
                            .map_or(ExternalTone::Neutral, ExternalTone::parse);
                        bridge.emit_toast(tone, title, message)?;
                    }
                    Some(LuaValue::Str(msg)) => {
                        bridge.emit_toast(ExternalTone::Neutral, None, msg.clone())?;
                    }
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.emit_toast expects a table or message string".to_string(),
                        ));
                    }
                }
                Ok(Vec::new())
            }
            "pawsh.i18n_locale" => Ok(vec![LuaValue::Str(bridge.i18n_locale().to_string())]),
            "pawsh.i18n_t" => {
                let key = arg_str(&args, 0)?;
                let translated = match args.get(1) {
                    Some(LuaValue::Table(tbl)) => {
                        let pairs: Vec<(String, String)> = tbl
                            .lock()
                            .pairs()
                            .into_iter()
                            .map(|(k, v)| (k.to_lua_string(), v.to_lua_string()))
                            .collect();
                        let borrowed: Vec<(&str, &str)> = pairs
                            .iter()
                            .map(|(k, v)| (k.as_str(), v.as_str()))
                            .collect();
                        bridge.i18n_t_args(&key, &borrowed)
                    }
                    _ => bridge.i18n_t(&key),
                };
                Ok(vec![LuaValue::Str(translated)])
            }
            "pawsh.i18n_register" => {
                let (locale, ns, entries_tbl) = match args.first() {
                    Some(LuaValue::Table(spec)) => {
                        let g = spec.lock();
                        let locale = tbl_req_str(&g, "locale", "pawsh.i18n_register")?;
                        let ns = tbl_opt_str(&g, "namespace")
                            .or_else(|| tbl_opt_str(&g, "ns"))
                            .unwrap_or_default();
                        let LuaValue::Table(entries) = g.get_str("entries") else {
                            return Err(RuntimeError::InvalidArgument(
                                "pawsh.i18n_register requires table field 'entries'".to_string(),
                            ));
                        };
                        (locale, ns, entries)
                    }
                    Some(LuaValue::Str(locale)) => {
                        let ns = args
                            .get(1)
                            .and_then(LuaValue::as_str)
                            .unwrap_or("")
                            .to_string();
                        let Some(LuaValue::Table(entries)) = args.get(2).cloned() else {
                            return Err(RuntimeError::InvalidArgument(
                                "pawsh.i18n_register expects (locale, namespace, entries_table)"
                                    .to_string(),
                            ));
                        };
                        (locale.clone(), ns, entries)
                    }
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.i18n_register expects (locale, namespace, entries) or a table"
                                .to_string(),
                        ));
                    }
                };
                let entries: Vec<(String, String)> = entries_tbl
                    .lock()
                    .pairs()
                    .into_iter()
                    .map(|(k, v)| (k.to_lua_string(), v.to_lua_string()))
                    .collect();
                bridge.i18n_register(&locale, &ns, entries)?;
                Ok(Vec::new())
            }
            unknown => Err(RuntimeError::LuaRuntime(format!(
                "unknown builtin '{unknown}'"
            ))),
        }
    }
}

fn arg_str(args: &[LuaValue], idx: usize) -> Result<String, RuntimeError> {
    args.get(idx).map(LuaValue::to_lua_string).ok_or_else(|| {
        RuntimeError::InvalidArgument(format!("missing string argument at position {}", idx + 1))
    })
}

fn tbl_req_str(tbl: &LuaTable, field: &str, api: &str) -> Result<String, RuntimeError> {
    tbl_opt_str(tbl, field).ok_or_else(|| {
        RuntimeError::InvalidArgument(format!("{api} requires string field '{field}'"))
    })
}

fn tbl_opt_str(tbl: &LuaTable, field: &str) -> Option<String> {
    match tbl.get_str(field) {
        LuaValue::Str(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

fn usize_to_lua_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Lua float-to-integer coercion uses Rust saturating f64-to-i64 conversion"
)]
fn lua_f64_to_i64(f: f64) -> i64 {
    f as i64
}

fn simple_lua_format(fmt_str: &str, args: &[LuaValue]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(fmt_str.len());
    let mut chars = fmt_str.chars();
    let mut arg_idx = 0usize;
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.next() {
                Some('%') | None => out.push('%'),
                Some('s') => {
                    if let Some(a) = args.get(arg_idx) {
                        out.push_str(&a.to_lua_string());
                    }
                    arg_idx += 1;
                }
                Some('d' | 'i') => {
                    if let Some(a) = args.get(arg_idx).and_then(LuaValue::as_i64) {
                        let _ = write!(out, "{a}");
                    }
                    arg_idx += 1;
                }
                Some('f') => {
                    if let Some(a) = args.get(arg_idx).and_then(LuaValue::as_f64) {
                        let _ = write!(out, "{a:.2}");
                    }
                    arg_idx += 1;
                }
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginCapabilities;

    #[test]
    fn lua_vm_executes_full_plugin_script_with_closures_tables_and_all_pawsh_apis() {
        let script = r##"
local count = 0
local items = { "alpha", "beta", "gamma" }
table.insert(items, "delta")

local function make_greeting(prefix)
    return function(args)
        count = count + 1
        local target = "world"
        if args and args.name then
            target = args.name
        end
        return prefix .. " " .. string.upper(target) .. " #" .. tostring(count)
    end
end

pawsh.register_command({
    id = "ext.lua.greet",
    title = "Lua Greet",
    description = "Greets via closure",
    category = "Demo",
    handler = make_greeting("Hello"),
})

pawsh.register_keybinding({
    command_id = "ext.lua.greet",
    macos = "cmd-alt-9",
    other = "ctrl-alt-9",
})

local joined = table.concat(items, ",")
pawsh.set_status_segment({
    id = "lua_seg",
    text = "Items: " .. tostring(#items),
    align = "right",
    tone = "accent",
    tooltip = joined,
})

pawsh.add_highlight_rule({
    id = "hl_critical",
    pattern = "CRITICAL",
    fg = "#ff5555",
    bold = true,
    priority = 10,
})

pawsh.register_quick_connect({
    id = "qc_devbox",
    title = "Dev Box",
    subtitle = "local sandbox",
    transport_id = "local",
    badge = "LUA",
})

pawsh.define_setting({
    key = "refresh_sec",
    label = "Refresh Interval",
    type = "number",
    default = 5,
})

pawsh.on_session_event("session_opened", function(ev)
    pawsh.set_status_segment("lua_seg", "Opened: " .. ev.label, { tone = "success" })
end)

pawsh.log("info", "lua plugin initialized")
"##;

        let caps = PluginCapabilities::COMMANDS
            | PluginCapabilities::KEYBINDINGS
            | PluginCapabilities::STATUS_BAR_UI
            | PluginCapabilities::ROW_HIGHLIGHTER
            | PluginCapabilities::QUICK_CONNECT
            | PluginCapabilities::SESSION_HOOKS
            | PluginCapabilities::SETTINGS_UI;

        let mut bridge = PluginHostBridge::new(PluginId::from("com.test.lua"), caps);
        let mut vm = LuaVm::new(PluginId::from("com.test.lua"), SandboxLimits::default());
        vm.eval_chunk(script, &mut bridge).unwrap();

        assert_eq!(bridge.contributions().commands.len(), 1);
        assert_eq!(bridge.contributions().keybindings.len(), 1);
        assert_eq!(bridge.contributions().status_segments[0].text, "Items: 4");
        assert_eq!(
            bridge.contributions().status_segments[0].tooltip.as_deref(),
            Some("alpha,beta,gamma,delta")
        );
        assert_eq!(bridge.contributions().highlight_rules.len(), 1);
        assert_eq!(bridge.contributions().quick_connect.len(), 1);
        assert_eq!(bridge.contributions().settings.len(), 1);
        assert_eq!(bridge.contributions().session_hooks.len(), 1);

        // Execute registered closure command
        let res = vm
            .invoke_command("ext.lua.greet", None, r#"{"name":"pawsh"}"#, &mut bridge)
            .unwrap();
        assert_eq!(res.as_deref(), Some("\"Hello PAWSH #1\""));

        // Dispatch session event -> updates status bar segment dynamically
        vm.dispatch_session_event(
            "session_opened",
            &serde_json::json!({ "label": "prod-01" }),
            &mut bridge,
        )
        .unwrap();
        assert_eq!(
            bridge.contributions().status_segments[0].text,
            "Opened: prod-01"
        );
    }

    #[test]
    fn lua_vm_enforces_fuel_limit_and_blocks_os_escape() {
        let mut bridge =
            PluginHostBridge::new(PluginId::from("com.test.loop"), PluginCapabilities::empty());
        let limits = SandboxLimits {
            max_fuel: 2_000,
            ..SandboxLimits::default()
        };
        let mut vm = LuaVm::new(PluginId::from("com.test.loop"), limits);
        let err = vm
            .eval_chunk("while true do local x = 1 end", &mut bridge)
            .unwrap_err();
        assert!(matches!(err, RuntimeError::FuelExhausted { .. }));

        // Verify os/io are nil (zero escape surface)
        let mut vm2 = LuaVm::new(PluginId::from("com.test.safe"), SandboxLimits::default());
        let vals = vm2
            .eval_chunk("return type(os), type(io), type(package)", &mut bridge)
            .unwrap();
        assert_eq!(vals[0].as_str(), Some("nil"));
        assert_eq!(vals[1].as_str(), Some("nil"));
        assert_eq!(vals[2].as_str(), Some("nil"));
    }

    #[test]
    fn lua_vm_supports_loops_pairs_ipairs_recursion_cap_and_pcall_cannot_bypass_capabilities() {
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.ctrl"),
            PluginCapabilities::COMMANDS,
        );
        let mut vm = LuaVm::new(
            PluginId::from("com.test.ctrl"),
            SandboxLimits {
                max_call_depth: 10,
                ..SandboxLimits::default()
            },
        );
        let vals = vm
            .eval_chunk(
                r"
local total = 0
for i = 1, 5 do
    total = total + i
end
local arr = { 10, 20, 30 }
local arr_sum = 0
for idx, val in ipairs(arr) do
    arr_sum = arr_sum + idx * val
end
local map = { a = 2, b = 3 }
local kv_sum = 0
for k, v in pairs(map) do
    kv_sum = kv_sum + v
end
local j = json.decode(json.encode({ ok = true, n = total }))
return total, arr_sum, kv_sum, j.n
",
                &mut bridge,
            )
            .unwrap();
        assert_eq!(vals[0].as_i64(), Some(15));
        assert_eq!(vals[1].as_i64(), Some(140));
        assert_eq!(vals[2].as_i64(), Some(5));
        assert_eq!(vals[3].as_i64(), Some(15));

        // Recursion limit enforced cleanly
        let rec_err = vm
            .eval_chunk("local function f(n) return f(n + 1) end; f(1)", &mut bridge)
            .unwrap_err();
        assert!(matches!(rec_err, RuntimeError::CallDepthExceeded { .. }));

        // pcall MUST NOT swallow capability denials
        let cap_err = vm
            .eval_chunk(
                r#"pcall(function() pawsh.set_status_segment({ id = "x", text = "bypass" }) end)"#,
                &mut bridge,
            )
            .unwrap_err();
        assert!(matches!(
            cap_err,
            RuntimeError::CapabilityDenied {
                capability: "STATUS_BAR_UI",
                ..
            }
        ));
    }

    #[test]
    fn lua_vm_exposes_dynamic_i18n_locale_t_and_register() {
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.i18n_lua"),
            PluginCapabilities::empty(),
        );
        let mut vm = LuaVm::new(
            PluginId::from("com.test.i18n_lua"),
            SandboxLimits::default(),
        );
        let script = r#"
pawsh.i18n_register("en", "ext_demo", {
    greeting = "Hello {name}",
    title = "Demo Plugin",
})
pawsh.i18n_register("zh-CN", "ext_demo", {
    greeting = "你好 {name}",
    title = "示例插件",
})
return pawsh.i18n_locale(), pawsh.i18n_t("ext_demo.title"), pawsh.i18n_t("ext_demo.greeting", { name = "Pawsh" })
"#;
        let vals = vm.eval_chunk(script, &mut bridge).unwrap();
        assert_eq!(vals[0].as_str(), Some("en"));
        assert_eq!(vals[1].as_str(), Some("Demo Plugin"));
        assert_eq!(vals[2].as_str(), Some("Hello Pawsh"));

        bridge.i18n().set_locale(pawsh_core::Locale::ZhCn);
        let zh_vals = vm
            .eval_chunk(
                r#"return pawsh.i18n_locale(), pawsh.i18n_t("ext_demo.title"), pawsh.i18n_t("ext_demo.greeting", { name = "Pawsh" })"#,
                &mut bridge,
            )
            .unwrap();
        assert_eq!(zh_vals[0].as_str(), Some("zh-CN"));
        assert_eq!(zh_vals[1].as_str(), Some("示例插件"));
        assert_eq!(zh_vals[2].as_str(), Some("你好 Pawsh"));
    }
}
