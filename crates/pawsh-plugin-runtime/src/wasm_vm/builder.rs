//! WebAssembly value/type wrappers and a lightweight pure-Rust WebAssembly binary builder
//! retained for constructing programmatic `.wasm` test fixtures alongside WAT and compiled
//! `rustc --target wasm32-unknown-unknown` modules.

use crate::api::RuntimeError;

/// WASM linear memory page size (`64 KiB`).
pub const WASM_PAGE_SIZE: usize = 65_536;

/// WebAssembly core value types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
}

impl ValType {
    pub const fn to_byte(self) -> u8 {
        match self {
            Self::I32 => 0x7F,
            Self::I64 => 0x7E,
            Self::F32 => 0x7D,
            Self::F64 => 0x7C,
        }
    }
}

/// Runtime value marshaled across the WASM boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WasmVal {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
}

impl WasmVal {
    pub fn as_i32(self) -> Result<i32, RuntimeError> {
        match self {
            Self::I32(v) => Ok(v),
            other => Err(RuntimeError::WasmTrap(format!(
                "expected i32 result, got {other:?}"
            ))),
        }
    }

    pub fn as_i64(self) -> Result<i64, RuntimeError> {
        match self {
            Self::I64(v) => Ok(v),
            other => Err(RuntimeError::WasmTrap(format!(
                "expected i64 result, got {other:?}"
            ))),
        }
    }

    pub(crate) fn to_wasmi(self) -> wasmi::Val {
        match self {
            Self::I32(v) => wasmi::Val::I32(v),
            Self::I64(v) => wasmi::Val::I64(v),
            Self::F32(v) => wasmi::Val::F32(v.into()),
            Self::F64(v) => wasmi::Val::F64(v.into()),
        }
    }

    pub(crate) fn from_wasmi(val: &wasmi::Val) -> Result<Self, RuntimeError> {
        match val {
            wasmi::Val::I32(v) => Ok(Self::I32(*v)),
            wasmi::Val::I64(v) => Ok(Self::I64(*v)),
            wasmi::Val::F32(v) => Ok(Self::F32((*v).into())),
            wasmi::Val::F64(v) => Ok(Self::F64((*v).into())),
            other => Err(RuntimeError::WasmTrap(format!(
                "unsupported WASM return value type: {other:?}"
            ))),
        }
    }
}

/// Function signature descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

/// Export kind tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Table,
    Memory,
    Global,
}

fn wasm_len_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn wasm_len_i32(len: usize) -> i32 {
    i32::try_from(len).unwrap_or(i32::MAX)
}

/// Minimal pure-Rust WebAssembly 1.0 binary encoder for constructing valid `.wasm` modules
/// in integration tests, SDK tooling, and embedded plugin fixtures.
#[derive(Clone, Debug, Default)]
pub struct WasmBinaryBuilder {
    types: Vec<FuncType>,
    imports: Vec<(String, String, u32)>,
    func_type_indices: Vec<u32>,
    memory_pages: Option<(u32, Option<u32>)>,
    exports: Vec<(String, u8, u32)>,
    bodies: Vec<(Vec<(u32, ValType)>, Vec<u8>)>,
    data_segments: Vec<(u32, Vec<u8>)>,
}

impl WasmBinaryBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_type(&mut self, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        let idx = wasm_len_u32(self.types.len());
        self.types.push(FuncType { params, results });
        idx
    }

    pub fn add_func_import(&mut self, module: &str, name: &str, type_idx: u32) -> u32 {
        let idx = wasm_len_u32(self.imports.len());
        self.imports
            .push((module.to_string(), name.to_string(), type_idx));
        idx
    }

    pub fn set_memory(&mut self, min_pages: u32, max_pages: Option<u32>) {
        self.memory_pages = Some((min_pages, max_pages));
    }

    pub fn add_function(
        &mut self,
        type_idx: u32,
        locals: Vec<(u32, ValType)>,
        body_code: Vec<u8>,
    ) -> u32 {
        let func_idx = wasm_len_u32(self.imports.len() + self.func_type_indices.len());
        self.func_type_indices.push(type_idx);
        self.bodies.push((locals, body_code));
        func_idx
    }

    pub fn export_func(&mut self, name: &str, func_idx: u32) {
        self.exports.push((name.to_string(), 0x00, func_idx));
    }

    pub fn export_memory(&mut self, name: &str) {
        self.exports.push((name.to_string(), 0x02, 0));
    }

    pub fn add_data(&mut self, offset: u32, bytes: &[u8]) -> (i32, i32) {
        self.data_segments.push((offset, bytes.to_vec()));
        (offset.cast_signed(), wasm_len_i32(bytes.len()))
    }

    /// Emits a valid WebAssembly 1.0 binary byte vector.
    pub fn finish(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\0asm\x01\x00\x00\x00");

        if !self.types.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.types.len()), &mut sec);
            for ty in &self.types {
                sec.push(0x60);
                encode_u32(wasm_len_u32(ty.params.len()), &mut sec);
                for p in &ty.params {
                    sec.push(p.to_byte());
                }
                encode_u32(wasm_len_u32(ty.results.len()), &mut sec);
                for r in &ty.results {
                    sec.push(r.to_byte());
                }
            }
            push_section(&mut out, 1, &sec);
        }

        if !self.imports.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.imports.len()), &mut sec);
            for (m, n, ty_idx) in &self.imports {
                encode_str(m, &mut sec);
                encode_str(n, &mut sec);
                sec.push(0x00);
                encode_u32(*ty_idx, &mut sec);
            }
            push_section(&mut out, 2, &sec);
        }

        if !self.func_type_indices.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.func_type_indices.len()), &mut sec);
            for idx in &self.func_type_indices {
                encode_u32(*idx, &mut sec);
            }
            push_section(&mut out, 3, &sec);
        }

        if let Some((min, max)) = self.memory_pages {
            let mut sec = Vec::new();
            encode_u32(1, &mut sec);
            if let Some(m) = max {
                sec.push(0x01);
                encode_u32(min, &mut sec);
                encode_u32(m, &mut sec);
            } else {
                sec.push(0x00);
                encode_u32(min, &mut sec);
            }
            push_section(&mut out, 5, &sec);
        }

        if !self.exports.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.exports.len()), &mut sec);
            for (name, kind, idx) in &self.exports {
                encode_str(name, &mut sec);
                sec.push(*kind);
                encode_u32(*idx, &mut sec);
            }
            push_section(&mut out, 7, &sec);
        }

        if !self.bodies.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.bodies.len()), &mut sec);
            for (locals, code) in &self.bodies {
                let mut body = Vec::new();
                encode_u32(wasm_len_u32(locals.len()), &mut body);
                for (cnt, vt) in locals {
                    encode_u32(*cnt, &mut body);
                    body.push(vt.to_byte());
                }
                body.extend_from_slice(code);
                body.push(0x0B);
                encode_u32(wasm_len_u32(body.len()), &mut sec);
                sec.extend_from_slice(&body);
            }
            push_section(&mut out, 10, &sec);
        }

        if !self.data_segments.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.data_segments.len()), &mut sec);
            for (offset, bytes) in &self.data_segments {
                sec.push(0x00);
                sec.push(0x41);
                encode_i32(offset.cast_signed(), &mut sec);
                sec.push(0x0B);
                encode_u32(wasm_len_u32(bytes.len()), &mut sec);
                sec.extend_from_slice(bytes);
            }
            push_section(&mut out, 11, &sec);
        }

        out
    }
}

/// Encodes an unsigned 32-bit LEB128 integer into `out`.
pub fn encode_u32(mut val: u32, out: &mut Vec<u8>) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

/// Encodes a signed 32-bit LEB128 integer into `out`.
pub fn encode_i32(mut val: i32, out: &mut Vec<u8>) {
    loop {
        let byte = val.to_le_bytes()[0] & 0x7F;
        val >>= 7;
        let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
        if done {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn encode_str(s: &str, out: &mut Vec<u8>) {
    encode_u32(wasm_len_u32(s.len()), out);
    out.extend_from_slice(s.as_bytes());
}

fn push_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
    out.push(id);
    encode_u32(wasm_len_u32(payload.len()), out);
    out.extend_from_slice(payload);
}
