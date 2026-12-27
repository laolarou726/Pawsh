//! Sandboxed Lua stdlib helpers and complete capability-gated `pawsh.*` host API bindings.

use super::{LuaKey, LuaTable, LuaValue, LuaVm, lua_f64_to_i64, usize_to_lua_i64};
use crate::api::{
    ExternalCommandRegistration, ExternalKeybindingRegistration, ExternalSettingKind,
    ExternalStatusAlign, ExternalTone, HighlightRuleInput, PluginHostBridge, RuntimeError,
    StatusSegmentInput,
};
use crate::capabilities_io::{
    ExternalHttpRequest, ExternalScrollbackRequest, ExternalTerminalWriteRequest,
};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

impl LuaVm {
    pub(super) fn call_builtin(
        &mut self,
        name: &'static str,
        args: Vec<LuaValue>,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        self.consume_fuel()?;
        if name.starts_with("pawsh.") {
            return self.call_pawsh_builtin(name, &args, bridge);
        }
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
                    // Never swallow sandbox security or fuel errors inside pcall!
                    Err(
                        err @ (RuntimeError::FuelExhausted { .. }
                        | RuntimeError::CapabilityDenied { .. }
                        | RuntimeError::NetworkDenied { .. }
                        | RuntimeError::FilesystemDenied { .. }
                        | RuntimeError::TerminalDenied { .. }),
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
            "string.split" => {
                let s = arg_str(&args, 0)?;
                let sep = args.get(1).and_then(LuaValue::as_str).unwrap_or(" ");
                let mut tbl = LuaTable::new();
                for (idx, part) in s.split(sep).enumerate() {
                    tbl.set(
                        LuaKey::Int(usize_to_lua_i64(idx + 1)),
                        LuaValue::Str(part.to_string()),
                        self.limits.max_table_entries,
                    )
                    .map_err(RuntimeError::LuaRuntime)?;
                }
                Ok(vec![LuaValue::Table(Arc::new(Mutex::new(tbl)))])
            }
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
                let hay_bytes = haystack.as_bytes();
                let needle_bytes = needle.as_bytes();
                let init = args.get(2).and_then(LuaValue::as_i64).unwrap_or(1);
                let norm_init = if init < 0 {
                    usize_to_lua_i64(hay_bytes.len()) + init + 1
                } else {
                    init
                };
                let start_byte = if norm_init <= 1 {
                    0usize
                } else {
                    usize::try_from(norm_init - 1)
                        .unwrap_or(hay_bytes.len())
                        .min(hay_bytes.len())
                };
                let found_rel = if needle_bytes.is_empty() {
                    Some(0)
                } else {
                    hay_bytes[start_byte..]
                        .windows(needle_bytes.len())
                        .position(|w| w == needle_bytes)
                };
                if let Some(pos) = found_rel {
                    let abs_start = start_byte + pos + 1;
                    let abs_end = if needle_bytes.is_empty() {
                        abs_start.saturating_sub(1)
                    } else {
                        abs_start + needle_bytes.len() - 1
                    };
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
                let limit = self.limits.max_string_bytes;
                if pat.is_empty() {
                    let count = s.chars().count().saturating_add(1);
                    let needed = s.len().saturating_add(count.saturating_mul(repl.len()));
                    if needed > limit {
                        return Err(RuntimeError::LuaRuntime(
                            "string.gsub exceeded sandbox string limit".to_string(),
                        ));
                    }
                    let replaced = s.replace("", &repl);
                    return Ok(vec![
                        LuaValue::Str(replaced),
                        LuaValue::Int(usize_to_lua_i64(count)),
                    ]);
                }
                let mut out = String::new();
                let mut last_end = 0usize;
                let mut count = 0usize;
                for (start, matched) in s.match_indices(&pat) {
                    let prefix = &s[last_end..start];
                    let next_len = out
                        .len()
                        .saturating_add(prefix.len())
                        .saturating_add(repl.len());
                    if next_len > limit {
                        return Err(RuntimeError::LuaRuntime(
                            "string.gsub exceeded sandbox string limit".to_string(),
                        ));
                    }
                    out.push_str(prefix);
                    out.push_str(&repl);
                    last_end = start + matched.len();
                    count += 1;
                }
                let tail = &s[last_end..];
                if out.len().saturating_add(tail.len()) > limit {
                    return Err(RuntimeError::LuaRuntime(
                        "string.gsub exceeded sandbox string limit".to_string(),
                    ));
                }
                out.push_str(tail);
                Ok(vec![
                    LuaValue::Str(out),
                    LuaValue::Int(usize_to_lua_i64(count)),
                ])
            }
            "string.format" => {
                let fmt_str = arg_str(&args, 0)?;
                let formatted = simple_lua_format(&fmt_str, &args[1..]);
                if formatted.len() > self.limits.max_string_bytes {
                    return Err(RuntimeError::LuaRuntime(
                        "string.format exceeded sandbox string limit".to_string(),
                    ));
                }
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
                if args.len() > self.limits.max_string_bytes {
                    return Err(RuntimeError::LuaRuntime(
                        "string.char exceeded sandbox string limit".to_string(),
                    ));
                }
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
                let limit = self.limits.max_string_bytes;
                let items = t.lock().ipairs();
                let mut out = String::new();
                for (idx, (_, val)) in items.into_iter().enumerate() {
                    let part = val.to_lua_string();
                    let sep_len = if idx > 0 { sep.len() } else { 0 };
                    if out.len().saturating_add(sep_len).saturating_add(part.len()) > limit {
                        return Err(RuntimeError::LuaRuntime(
                            "table.concat exceeded sandbox string limit".to_string(),
                        ));
                    }
                    if idx > 0 {
                        out.push_str(sep);
                    }
                    out.push_str(&part);
                }
                Ok(vec![LuaValue::Str(out)])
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
                let v = match args.first() {
                    Some(val) => val.to_json().map_err(RuntimeError::LuaRuntime)?,
                    None => serde_json::Value::Null,
                };
                let encoded = v.to_string();
                if encoded.len() > self.limits.max_string_bytes {
                    return Err(RuntimeError::LuaRuntime(
                        "json.encode exceeded sandbox string limit".to_string(),
                    ));
                }
                Ok(vec![LuaValue::Str(encoded)])
            }
            "json.decode" => {
                let raw = arg_str(&args, 0)?;
                let parsed: serde_json::Value = serde_json::from_str(&raw)
                    .map_err(|e| RuntimeError::LuaRuntime(format!("json.decode failed: {e}")))?;
                let lv = LuaValue::from_json(&parsed, self.limits.max_table_entries)
                    .map_err(RuntimeError::LuaRuntime)?;
                Ok(vec![lv])
            }
            unknown => Err(RuntimeError::LuaRuntime(format!(
                "unknown builtin '{unknown}'"
            ))),
        }
    }

    fn call_pawsh_builtin(
        &mut self,
        name: &'static str,
        args: &[LuaValue],
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<LuaValue>, RuntimeError> {
        match name {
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
            "pawsh.now_secs" => {
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
                Ok(vec![LuaValue::Int(secs)])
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
                        let icon = tbl_opt_str(&g, "icon");
                        let tooltip = tbl_opt_str(&g, "tooltip");
                        let click_command = tbl_opt_str(&g, "click_command");
                        bridge.set_status_segment_full(StatusSegmentInput {
                            id,
                            text,
                            align,
                            tone,
                            icon,
                            tooltip,
                            click_command,
                        })?;
                    }
                    Some(LuaValue::Str(id)) => {
                        let text = args
                            .get(1)
                            .map_or_else(String::new, LuaValue::to_lua_string);
                        let (align, tone, icon, tooltip, click_command) = match args.get(2) {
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
                                    tbl_opt_str(&g, "icon"),
                                    tbl_opt_str(&g, "tooltip"),
                                    tbl_opt_str(&g, "click_command"),
                                )
                            }
                            _ => (
                                ExternalStatusAlign::Left,
                                ExternalTone::Neutral,
                                None,
                                None,
                                None,
                            ),
                        };
                        bridge.set_status_segment_full(StatusSegmentInput {
                            id: id.clone(),
                            text,
                            align,
                            tone,
                            icon,
                            tooltip,
                            click_command,
                        })?;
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
                let fg_hex = tbl_opt_str(&g, "fg");
                let bg_hex = tbl_opt_str(&g, "bg");
                let bold = g.get_str("bold").is_truthy();
                let italic = g.get_str("italic").is_truthy();
                let underline = g.get_str("underline").is_truthy();
                let priority = g.get_str("priority").as_i64().map_or(50u16, |v| {
                    u16::try_from(v.clamp(0, i64::from(u16::MAX))).unwrap_or(u16::MAX)
                });
                bridge.add_highlight_rule(HighlightRuleInput {
                    id,
                    pattern,
                    is_regex,
                    case_insensitive,
                    fg_hex,
                    bg_hex,
                    bold,
                    italic,
                    underline,
                    priority,
                })?;
                Ok(Vec::new())
            }
            "pawsh.on_session_event" => {
                let event_name = arg_str(args, 0)?;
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
                let payload = g
                    .get_str("payload")
                    .to_json()
                    .map_err(RuntimeError::LuaRuntime)?;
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
                let default_value = g
                    .get_str("default")
                    .to_json()
                    .map_err(RuntimeError::LuaRuntime)?;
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
            "pawsh.set_panel" => {
                let Some(val) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.set_panel expects a panel table".to_string(),
                    ));
                };
                let json = val.to_json().map_err(RuntimeError::LuaRuntime)?.to_string();
                bridge.set_declarative_panel_json(&json)?;
                Ok(Vec::new())
            }
            "pawsh.terminal_read" => {
                let req = match args.first() {
                    Some(LuaValue::Table(t)) => {
                        let g = t.lock();
                        let max_lines = g
                            .get_str("max_lines")
                            .as_i64()
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(50);
                        ExternalScrollbackRequest {
                            session_id: tbl_opt_str(&g, "session_id"),
                            max_lines,
                        }
                    }
                    Some(v) if v.as_i64().is_some() => ExternalScrollbackRequest {
                        session_id: None,
                        max_lines: v.as_i64().and_then(|n| u32::try_from(n).ok()).unwrap_or(50),
                    },
                    _ => ExternalScrollbackRequest {
                        session_id: None,
                        max_lines: 50,
                    },
                };
                let resp = bridge.terminal_read_scrollback(&req)?;
                let val = serde_json::to_value(&resp)
                    .map_err(|e| RuntimeError::LuaRuntime(e.to_string()))?;
                let lv = LuaValue::from_json(&val, self.limits.max_table_entries)
                    .map_err(RuntimeError::LuaRuntime)?;
                Ok(vec![lv])
            }
            "pawsh.terminal_write" => {
                let req = match args.first() {
                    Some(LuaValue::Table(t)) => {
                        let g = t.lock();
                        ExternalTerminalWriteRequest {
                            session_id: tbl_opt_str(&g, "session_id"),
                            text: tbl_req_str(&g, "text", "pawsh.terminal_write")?,
                        }
                    }
                    Some(LuaValue::Str(text)) => ExternalTerminalWriteRequest {
                        session_id: args
                            .get(1)
                            .and_then(LuaValue::as_str)
                            .map(ToString::to_string),
                        text: text.clone(),
                    },
                    _ => {
                        return Err(RuntimeError::InvalidArgument(
                            "pawsh.terminal_write expects (text, [session_id]) or a table"
                                .to_string(),
                        ));
                    }
                };
                bridge.terminal_write(&req)?;
                Ok(Vec::new())
            }
            "pawsh.http_request" => {
                let Some(LuaValue::Table(t)) = args.first() else {
                    return Err(RuntimeError::InvalidArgument(
                        "pawsh.http_request expects a table { url, method, headers, body }"
                            .to_string(),
                    ));
                };
                let req = {
                    let g = t.lock();
                    let url = tbl_req_str(&g, "url", "pawsh.http_request")?;
                    let method = tbl_opt_str(&g, "method").unwrap_or_else(|| "GET".to_string());
                    let body = tbl_opt_str(&g, "body");
                    let mut headers = BTreeMap::new();
                    if let LuaValue::Table(ht) = g.get_str("headers") {
                        let pairs = ht.lock().pairs();
                        for (k, v) in pairs {
                            headers.insert(k.to_lua_string(), v.to_lua_string());
                        }
                    }
                    ExternalHttpRequest {
                        method,
                        url,
                        headers,
                        body,
                    }
                };
                let resp = bridge.http_request(&req)?;
                let val = serde_json::to_value(&resp)
                    .map_err(|e| RuntimeError::LuaRuntime(e.to_string()))?;
                let lv = LuaValue::from_json(&val, self.limits.max_table_entries)
                    .map_err(RuntimeError::LuaRuntime)?;
                Ok(vec![lv])
            }
            "pawsh.fs_read" => {
                let path = arg_str(args, 0)?;
                let resp = bridge.fs_read_file(&path)?;
                let val = serde_json::to_value(&resp)
                    .map_err(|e| RuntimeError::LuaRuntime(e.to_string()))?;
                let lv = LuaValue::from_json(&val, self.limits.max_table_entries)
                    .map_err(RuntimeError::LuaRuntime)?;
                Ok(vec![lv])
            }
            "pawsh.kv_get" => {
                let key = arg_str(args, 0)?;
                match bridge.kv_get(&key) {
                    Some(v) => Ok(vec![LuaValue::Str(v.to_string())]),
                    None => Ok(vec![LuaValue::Nil]),
                }
            }
            "pawsh.kv_set" => {
                let key = arg_str(args, 0)?;
                let val = arg_str(args, 1)?;
                bridge.kv_set(key, val)?;
                Ok(Vec::new())
            }
            "pawsh.i18n_locale" => Ok(vec![LuaValue::Str(bridge.i18n_locale().to_string())]),
            "pawsh.i18n_t" => {
                let key = arg_str(args, 0)?;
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
                "unknown pawsh builtin '{unknown}'"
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
