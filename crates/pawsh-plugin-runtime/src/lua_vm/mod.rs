//! Pure-Rust sandboxed Lua 5.x runtime (`Send + Sync`, zero `unsafe`, zero C/C++ deps)
//! exposing deterministic instruction fuel metering, hard memory/table/call-depth ceilings,
//! and the full capability-gated `pawsh.*` host API table.
//!
//! Engineering decision (see `docs/plugin-dev-guide.md`):
//! - `mlua` bundles C Lua 5.4 / C++ Luau via `cc`/`cmake`, violating Pawsh's strict Pure-Rust policy.
//! - `piccolo 0.3.3` is pure Rust, but its own `COMPATIBILITY.md` marks it experimental and leaves
//!   `tonumber`, `string.find`, `string.format`, `string.gsub`, `string.rep`, `table.insert`,
//!   `table.remove`, `table.concat`, and `table.sort` unimplemented, and `gc_arena::Arena` is
//!   `!Send + !Sync`.
//! - Therefore Pawsh retains and hardens this modular pure-Rust `lua_vm` with full stdlib helpers,
//!   `Send + Sync` thread safety, non-bypassable `pcall` capability guards, and 100% host API parity.

mod builtins;
mod eval;
mod lexer;
mod parser;

use crate::api::{PluginHostBridge, RuntimeError};
use crate::manifest::SandboxLimits;
use eval::Flow;
use lexer::tokenize;
use parking_lot::Mutex;
use parser::{Parser, Stmt};
use pawsh_core::PluginId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Maximum JSON/table nesting depth permitted when converting between Lua tables and JSON.
pub const MAX_LUA_JSON_DEPTH: usize = 64;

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

    pub fn to_json(&self) -> Result<serde_json::Value, String> {
        let mut visiting = HashSet::new();
        self.to_json_inner(0, &mut visiting)
    }

    pub(super) fn to_json_inner(
        &self,
        depth: usize,
        visiting: &mut HashSet<usize>,
    ) -> Result<serde_json::Value, String> {
        if depth > MAX_LUA_JSON_DEPTH {
            return Err(format!(
                "JSON encoding depth exceeded limit ({MAX_LUA_JSON_DEPTH})"
            ));
        }
        let seq_n = self.seq_len();
        if seq_n > 0 && seq_n == self.entries.len() {
            let mut arr = Vec::with_capacity(seq_n);
            for i in 1..=seq_n {
                let val = match i64::try_from(i)
                    .ok()
                    .and_then(|k| self.entries.get(&LuaKey::Int(k)))
                {
                    Some(v) => v.to_json_inner(depth + 1, visiting)?,
                    None => serde_json::Value::Null,
                };
                arr.push(val);
            }
            Ok(serde_json::Value::Array(arr))
        } else {
            let mut map = serde_json::Map::new();
            for (k, v) in &self.entries {
                let ks = match k {
                    LuaKey::Int(i) => i.to_string(),
                    LuaKey::Bool(b) => b.to_string(),
                    LuaKey::Str(s) => s.clone(),
                };
                map.insert(ks, v.to_json_inner(depth + 1, visiting)?);
            }
            Ok(serde_json::Value::Object(map))
        }
    }
}

/// Lexically scoped environment frame for closures and local variables.
#[derive(Debug)]
pub(super) struct Scope {
    pub(super) vars: HashMap<String, LuaValue>,
    pub(super) parent: Option<Arc<Mutex<Scope>>>,
}

impl Scope {
    pub(super) fn new(parent: Option<Arc<Mutex<Scope>>>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            vars: HashMap::new(),
            parent,
        }))
    }
}

/// First-class user-defined Lua closure capturing its lexical environment.
#[derive(Clone)]
pub struct LuaClosure {
    pub(in crate::lua_vm) params: Vec<String>,
    pub(in crate::lua_vm) body: Vec<Stmt>,
    pub(in crate::lua_vm) env: Arc<Mutex<Scope>>,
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

    pub(super) fn to_key(&self) -> Result<LuaKey, String> {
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

    pub fn to_json(&self) -> Result<serde_json::Value, String> {
        let mut visiting = HashSet::new();
        self.to_json_inner(0, &mut visiting)
    }

    pub(super) fn to_json_inner(
        &self,
        depth: usize,
        visiting: &mut HashSet<usize>,
    ) -> Result<serde_json::Value, String> {
        if depth > MAX_LUA_JSON_DEPTH {
            return Err(format!(
                "JSON encoding depth exceeded limit ({MAX_LUA_JSON_DEPTH})"
            ));
        }
        match self {
            Self::Nil | Self::Closure(_) | Self::Builtin(_) => Ok(serde_json::Value::Null),
            Self::Bool(b) => Ok(serde_json::Value::Bool(*b)),
            Self::Int(i) => Ok(serde_json::Value::Number((*i).into())),
            Self::Float(f) => Ok(serde_json::Number::from_f64(*f)
                .map_or(serde_json::Value::Null, serde_json::Value::Number)),
            Self::Str(s) => Ok(serde_json::Value::String(s.clone())),
            Self::Table(t) => {
                // Check cycle BEFORE locking `t` so cyclic tables fail cleanly instead of
                // deadlocking `parking_lot::Mutex` or overflowing the stack.
                let ptr_id = Arc::as_ptr(t) as usize;
                if !visiting.insert(ptr_id) {
                    return Err("cannot encode cyclic Lua table to JSON".to_string());
                }
                let res = t.lock().to_json_inner(depth + 1, visiting);
                visiting.remove(&ptr_id);
                res
            }
        }
    }

    pub fn from_json(val: &serde_json::Value, max_entries: usize) -> Result<Self, String> {
        Self::from_json_inner(val, max_entries, 0)
    }

    fn from_json_inner(
        val: &serde_json::Value,
        max_entries: usize,
        depth: usize,
    ) -> Result<Self, String> {
        if depth > MAX_LUA_JSON_DEPTH {
            return Err(format!(
                "JSON decoding depth exceeded limit ({MAX_LUA_JSON_DEPTH})"
            ));
        }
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
                        Self::from_json_inner(item, max_entries, depth + 1)?,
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
                        Self::from_json_inner(v, max_entries, depth + 1)?,
                        max_entries,
                    )?;
                }
                Ok(Self::Table(Arc::new(Mutex::new(t))))
            }
        }
    }
}

/// Fuel-metered, capability-enforcing pure-Rust Lua sandbox VM.
pub struct LuaVm {
    pub(super) plugin_id: PluginId,
    pub(super) limits: SandboxLimits,
    pub(super) globals: Arc<Mutex<Scope>>,
    pub(super) fuel_remaining: u64,
    pub(super) call_depth: usize,
    pub(super) command_handlers: HashMap<String, LuaValue>,
    pub(super) event_handlers: HashMap<String, Vec<LuaValue>>,
}

impl LuaVm {
    /// Creates a fresh sandboxed Lua VM populated ONLY with safe pure-Rust stdlib helpers
    /// and the `pawsh.*` host API table (no `os`, `io`, `package`, `debug`, `dofile`).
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
                ("split", "string.split"),
            ] {
                let _ = string_tbl.set(LuaKey::Str(k.to_string()), LuaValue::Builtin(b), 64);
            }
            g.vars.insert(
                "string".to_string(),
                LuaValue::Table(Arc::new(Mutex::new(string_tbl))),
            );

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

            let mut pawsh_tbl = LuaTable::new();
            for (k, b) in [
                ("log", "pawsh.log"),
                ("now_secs", "pawsh.now_secs"),
                ("register_command", "pawsh.register_command"),
                ("register_keybinding", "pawsh.register_keybinding"),
                ("set_status_segment", "pawsh.set_status_segment"),
                ("add_highlight_rule", "pawsh.add_highlight_rule"),
                ("on_session_event", "pawsh.on_session_event"),
                ("register_quick_connect", "pawsh.register_quick_connect"),
                ("define_setting", "pawsh.define_setting"),
                ("emit_toast", "pawsh.emit_toast"),
                ("set_panel", "pawsh.set_panel"),
                ("terminal_read", "pawsh.terminal_read"),
                ("terminal_write", "pawsh.terminal_write"),
                ("http_request", "pawsh.http_request"),
                ("fs_read", "pawsh.fs_read"),
                ("kv_get", "pawsh.kv_get"),
                ("kv_set", "pawsh.kv_set"),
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
            let json = first.to_json().map_err(RuntimeError::LuaRuntime)?;
            return Ok(Some(json.to_string()));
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

    pub(super) fn consume_fuel(&mut self) -> Result<(), RuntimeError> {
        if self.fuel_remaining == 0 {
            return Err(RuntimeError::FuelExhausted {
                plugin_id: self.plugin_id.clone(),
                limit: self.limits.max_fuel,
            });
        }
        self.fuel_remaining -= 1;
        Ok(())
    }
}

pub(super) fn usize_to_lua_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Saturating IEEE-754 `f64` truncation to `i64` with zero lossy `as` casts.
pub(super) fn lua_f64_to_i64(f: f64) -> i64 {
    if !f.is_finite() {
        return if f.is_sign_negative() {
            i64::MIN
        } else if f.is_nan() {
            0
        } else {
            i64::MAX
        };
    }
    let trunc = f.trunc();
    if trunc >= 9_223_372_036_854_776_000.0 {
        return i64::MAX;
    }
    if trunc <= -9_223_372_036_854_776_000.0 {
        return i64::MIN;
    }
    let bits = trunc.to_bits();
    let negative = (bits >> 63) != 0;
    let exp_raw = i32::try_from((bits >> 52) & 0x7FF).unwrap_or(0);
    if exp_raw < 1023 {
        return 0;
    }
    let exp = exp_raw - 1023;
    let mantissa = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let mag_u64 = if exp >= 52 {
        mantissa
            .checked_shl(u32::try_from(exp - 52).unwrap_or(63))
            .unwrap_or(u64::MAX)
    } else {
        mantissa >> u32::try_from(52 - exp).unwrap_or(0)
    };
    if negative {
        i64::try_from(mag_u64).map_or(i64::MIN, i64::saturating_neg)
    } else {
        i64::try_from(mag_u64).unwrap_or(i64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::ExternalCapabilities;
    use pawsh_core::{I18nRegistry, Locale};
    use pawsh_plugin_api::PluginCapabilities;

    #[test]
    fn lua_vm_executes_full_plugin_script_with_closures_tables_and_declarative_panel() {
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
    icon = "sparkles",
    tooltip = joined,
    click_command = "ext.lua.greet",
})

pawsh.set_panel({
    id = "demo_panel",
    title = "Demo Panel",
    placement = "right_drawer",
    nodes = {
        { kind = "text", text = "Hello from Lua", bold = true },
        { kind = "badge", label = "4 items", tone = "success" },
    },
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

pawsh.kv_set("k1", "v1")
assert(pawsh.kv_get("k1") == "v1")
pawsh.log("info", "lua plugin initialized")
"##;

        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        let scope = i18n.alloc_scope();
        let mut bridge = PluginHostBridge::with_external_capabilities(
            PluginId::from("com.test.lua"),
            ExternalCapabilities::COMMAND_PALETTE
                | ExternalCapabilities::KEYBINDINGS
                | ExternalCapabilities::STATUS_BAR
                | ExternalCapabilities::DECLARATIVE_UI
                | ExternalCapabilities::ROW_HIGHLIGHTER
                | ExternalCapabilities::QUICK_CONNECT
                | ExternalCapabilities::SESSION_EVENTS
                | ExternalCapabilities::SETTINGS_UI,
            Vec::new(),
            Vec::new(),
            i18n,
            scope,
        );
        let mut vm = LuaVm::new(PluginId::from("com.test.lua"), SandboxLimits::default());
        vm.eval_chunk(script, &mut bridge).unwrap();

        assert_eq!(bridge.contributions().commands.len(), 1);
        assert_eq!(bridge.contributions().keybindings.len(), 1);
        assert_eq!(bridge.contributions().status_segments[0].text, "Items: 4");
        assert_eq!(
            bridge.contributions().status_segments[0].icon.as_deref(),
            Some("sparkles")
        );
        assert_eq!(
            bridge.contributions().status_segments[0]
                .click_command
                .as_deref(),
            Some("ext.lua.greet")
        );
        assert_eq!(bridge.contributions().declarative_panels.len(), 1);
        assert_eq!(bridge.contributions().highlight_rules.len(), 1);
        assert_eq!(bridge.contributions().quick_connect.len(), 1);
        assert_eq!(bridge.contributions().settings.len(), 1);
        assert_eq!(bridge.contributions().session_hooks.len(), 1);

        let res = vm
            .invoke_command("ext.lua.greet", None, r#"{"name":"pawsh"}"#, &mut bridge)
            .unwrap();
        assert_eq!(res.as_deref(), Some("\"Hello PAWSH #1\""));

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

        let mut vm2 = LuaVm::new(PluginId::from("com.test.safe"), SandboxLimits::default());
        let vals = vm2
            .eval_chunk("return type(os), type(io), type(package)", &mut bridge)
            .unwrap();
        assert_eq!(vals[0].as_str(), Some("nil"));
        assert_eq!(vals[1].as_str(), Some("nil"));
        assert_eq!(vals[2].as_str(), Some("nil"));
    }

    #[test]
    fn lua_vm_pcall_cannot_bypass_capability_denials_and_i18n_works() {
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

        let vals = vm
            .eval_chunk(
                r#"
pawsh.i18n_register("en", "ext_demo", { title = "Demo" })
return pawsh.i18n_locale(), pawsh.i18n_t("ext_demo.title"), math.floor(-3.7), math.ceil(2.1)
"#,
                &mut bridge,
            )
            .unwrap();
        assert_eq!(vals[0].as_str(), Some("en"));
        assert_eq!(vals[1].as_str(), Some("Demo"));
        assert_eq!(vals[2].as_i64(), Some(-4));
        assert_eq!(vals[3].as_i64(), Some(3));
    }

    #[test]
    fn lua_vm_safety_utf8_string_find_cyclic_json_and_string_caps() {
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.safety"),
            PluginCapabilities::empty(),
        );
        let limits = SandboxLimits {
            max_string_bytes: 1_024,
            ..SandboxLimits::default()
        };
        let mut vm = LuaVm::new(PluginId::from("com.test.safety"), limits);

        // 1. Multi-byte UTF-8 `string.find` with `init` inside a multi-byte char MUST NOT panic!
        let found = vm
            .eval_chunk(r#"return string.find("你好", "好", 2)"#, &mut bridge)
            .unwrap();
        assert_eq!(found[0].as_i64(), Some(4));
        assert_eq!(found[1].as_i64(), Some(6));

        // 2. Cyclic table JSON encoding returns error instead of deadlocking or overflowing stack!
        let cyc_err = vm
            .eval_chunk(
                "local t = { a = 1 }\nt.self = t\nreturn json.encode(t)\n",
                &mut bridge,
            )
            .unwrap_err();
        assert!(matches!(cyc_err, RuntimeError::LuaRuntime(_)));

        // 3. Deeply nested JSON decoding returns error cleanly!
        let deep_json = format!("{}1{}", "[".repeat(80), "]".repeat(80));
        let deep_val: serde_json::Value = serde_json::from_str(&deep_json).unwrap();
        let depth_err = LuaValue::from_json(&deep_val, 256).unwrap_err();
        assert!(depth_err.contains("depth"));

        // 4. `string.gsub` enforces `max_string_bytes` (both empty and non-empty patterns)
        let gsub_empty_err = vm
            .eval_chunk(
                r#"return string.gsub(string.rep("a", 200), "", "0123456789")"#,
                &mut bridge,
            )
            .unwrap_err();
        assert!(matches!(gsub_empty_err, RuntimeError::LuaRuntime(_)));

        let gsub_expand_err = vm
            .eval_chunk(
                r#"return string.gsub(string.rep("a", 200), "a", "0123456789")"#,
                &mut bridge,
            )
            .unwrap_err();
        assert!(matches!(gsub_expand_err, RuntimeError::LuaRuntime(_)));

        // 5. `table.concat` enforces `max_string_bytes`
        let concat_err = vm
            .eval_chunk(
                r#"local chunk = string.rep("x", 400); return table.concat({chunk, chunk, chunk}, ",")"#,
                &mut bridge,
            )
            .unwrap_err();
        assert!(matches!(concat_err, RuntimeError::LuaRuntime(_)));
    }
}
