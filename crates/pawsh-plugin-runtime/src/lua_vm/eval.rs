//! Fuel-metered tree-walk evaluator for Pawsh's pure-Rust sandboxed Lua VM.

use super::parser::{AssignTarget, BinaryOp, Expr, Stmt, TableField, UnaryOp};
use super::{LuaClosure, LuaKey, LuaTable, LuaValue, LuaVm, Scope, usize_to_lua_i64};
use crate::api::{PluginHostBridge, RuntimeError};
use parking_lot::Mutex;
use std::sync::Arc;

pub(super) enum Flow {
    None,
    Break,
    Return(Vec<LuaValue>),
}

impl LuaVm {
    pub(super) fn lookup_var(env: &Arc<Mutex<Scope>>, name: &str) -> LuaValue {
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

    pub(super) fn assign_var(&self, env: &Arc<Mutex<Scope>>, name: &str, val: LuaValue) {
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

    pub(super) fn exec_block(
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

    pub(super) fn call_value(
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
}
