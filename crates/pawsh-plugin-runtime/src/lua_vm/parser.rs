//! Pure-Rust Lua 5.x AST and recursive-descent parser.

use super::lexer::Token;
use crate::api::RuntimeError;

#[derive(Clone, Debug)]
pub(super) enum Expr {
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
pub(super) enum TableField {
    Indexed(Expr, Expr),
    Named(String, Expr),
    Positional(Expr),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum UnaryOp {
    Neg,
    Not,
    Len,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum BinaryOp {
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
pub(super) enum AssignTarget {
    Var(String),
    Index(Expr, Expr),
}

#[derive(Clone, Debug)]
pub(super) enum Stmt {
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

pub(super) struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub(super) const fn new(tokens: Vec<Token>) -> Self {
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

    pub(super) fn parse_chunk(&mut self) -> Result<Vec<Stmt>, RuntimeError> {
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
