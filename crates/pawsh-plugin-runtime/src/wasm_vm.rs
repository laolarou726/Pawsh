//! Pure-Rust sandboxed WebAssembly MVP binary decoder and fuel-metered stack-machine VM.
//!
//! Zero external VM dependencies: implements full WASM 1.0 binary section decoding (Type, Import,
//! Function, Table, Memory, Global, Export, Start, Code, Data), structured control flow
//! (`block`/`loop`/`if`/`else`/`end`/`br`/`br_if`/`br_table`/`call`/`return`), `i32`/`i64`
//! arithmetic & bitwise operations, bounds-checked linear memory with hard page ceilings,
//! instruction fuel metering, and capability-gated `pawsh` host imports.

use crate::api::{PluginHostBridge, RuntimeError};
use crate::manifest::SandboxLimits;
use pawsh_core::PluginId;
use std::collections::HashMap;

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
    fn from_byte(b: u8) -> Result<Self, RuntimeError> {
        match b {
            0x7F => Ok(Self::I32),
            0x7E => Ok(Self::I64),
            0x7D => Ok(Self::F32),
            0x7C => Ok(Self::F64),
            _ => Err(RuntimeError::WasmDecode(format!(
                "unsupported value type byte 0x{b:02X}"
            ))),
        }
    }

    pub const fn to_byte(self) -> u8 {
        match self {
            Self::I32 => 0x7F,
            Self::I64 => 0x7E,
            Self::F32 => 0x7D,
            Self::F64 => 0x7C,
        }
    }

    const fn default_val(self) -> WasmVal {
        match self {
            Self::I32 => WasmVal::I32(0),
            Self::I64 => WasmVal::I64(0),
            Self::F32 => WasmVal::F32(0.0),
            Self::F64 => WasmVal::F64(0.0),
        }
    }
}

/// Runtime value stored on the WASM operand stack, locals, and globals.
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
                "expected i32 on stack, got {other:?}"
            ))),
        }
    }

    pub fn as_i64(self) -> Result<i64, RuntimeError> {
        match self {
            Self::I64(v) => Ok(v),
            other => Err(RuntimeError::WasmTrap(format!(
                "expected i64 on stack, got {other:?}"
            ))),
        }
    }
}

/// Decoded function signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

/// Decoded module import descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportDesc {
    Func(u32),
    Table,
    Memory { min: u32, max: Option<u32> },
    Global { val_type: ValType, mutable: bool },
}

/// Single entry in the WASM Import section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub desc: ImportDesc,
}

/// Export kind tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Table,
    Memory,
    Global,
}

/// Decoded WASM global definition.
#[derive(Clone, Copy, Debug)]
pub struct GlobalDef {
    pub val_type: ValType,
    pub mutable: bool,
    pub init: WasmVal,
}

/// Decoded active data segment.
#[derive(Clone, Debug)]
pub struct DataSegment {
    pub memory_idx: u32,
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// Decoded local function body.
#[derive(Clone, Debug)]
pub struct FuncBody {
    pub locals: Vec<ValType>,
    pub instrs: Vec<Instr>,
}

/// Pre-decoded WASM instruction with patched structured branch targets.
#[derive(Clone, Debug)]
pub enum Instr {
    Unreachable,
    Nop,
    Block {
        arity: usize,
        end_pc: usize,
    },
    Loop {
        arity: usize,
        end_pc: usize,
    },
    If {
        arity: usize,
        else_pc: Option<usize>,
        end_pc: usize,
    },
    Else {
        end_pc: usize,
    },
    End,
    Br(u32),
    BrIf(u32),
    BrTable {
        targets: Vec<u32>,
        default: u32,
    },
    Return,
    Call(u32),
    Drop,
    Select,

    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),

    I32Load(u32),
    I64Load(u32),
    I32Load8S(u32),
    I32Load8U(u32),
    I32Load16S(u32),
    I32Load16U(u32),
    I64Load8S(u32),
    I64Load8U(u32),
    I64Load16S(u32),
    I64Load16U(u32),
    I64Load32S(u32),
    I64Load32U(u32),

    I32Store(u32),
    I64Store(u32),
    I32Store8(u32),
    I32Store16(u32),
    I64Store8(u32),
    I64Store16(u32),
    I64Store32(u32),

    MemorySize,
    MemoryGrow,

    I32Const(i32),
    I64Const(i64),
    F32Const(f32),
    F64Const(f64),

    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,

    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,

    I32Clz,
    I32Ctz,
    I32Popcnt,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Rotl,
    I32Rotr,

    I64Clz,
    I64Ctz,
    I64Popcnt,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I64Rotl,
    I64Rotr,

    I32WrapI64,
    I64ExtendI32S,
    I64ExtendI32U,
}

/// Decoded WebAssembly module ready for sandboxed instantiation.
#[derive(Clone, Debug)]
pub struct WasmModule {
    pub types: Vec<FuncType>,
    pub func_imports: Vec<(String, String, u32)>,
    pub func_type_indices: Vec<u32>,
    pub memory_min_pages: u32,
    pub memory_max_pages: Option<u32>,
    pub globals: Vec<GlobalDef>,
    pub exports: HashMap<String, (ExportKind, u32)>,
    pub start_func: Option<u32>,
    pub bodies: Vec<FuncBody>,
    pub data_segments: Vec<DataSegment>,
}

impl WasmModule {
    /// Decodes a standard WebAssembly 1.0 binary (`.wasm`) into a validated [`WasmModule`].
    pub fn decode(bytes: &[u8]) -> Result<Self, RuntimeError> {
        let mut r = BinaryReader::new(bytes);
        let magic = r.read_bytes(4)?;
        if magic != b"\0asm" {
            return Err(RuntimeError::WasmDecode(
                "invalid WASM magic header (expected \\0asm)".to_string(),
            ));
        }
        let version = r.read_bytes(4)?;
        if version != [1, 0, 0, 0] {
            return Err(RuntimeError::WasmDecode(format!(
                "unsupported WASM version {version:?}"
            )));
        }

        let mut module = Self {
            types: Vec::new(),
            func_imports: Vec::new(),
            func_type_indices: Vec::new(),
            memory_min_pages: 0,
            memory_max_pages: None,
            globals: Vec::new(),
            exports: HashMap::new(),
            start_func: None,
            bodies: Vec::new(),
            data_segments: Vec::new(),
        };

        while !r.is_eof() {
            let section_id = r.read_u8()?;
            let section_len = r.read_var_u32()? as usize;
            let section_bytes = r.read_bytes(section_len)?;
            let mut sr = BinaryReader::new(section_bytes);

            match section_id {
                0 | 9 | 12 => {
                    // Custom / Element / DataCount sections — skip cleanly for MVP execution.
                }
                1 => {
                    // Type section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let tag = sr.read_u8()?;
                        if tag != 0x60 {
                            return Err(RuntimeError::WasmDecode(format!(
                                "expected func type 0x60, got 0x{tag:02X}"
                            )));
                        }
                        let n_params = sr.read_var_u32()?;
                        let mut params = Vec::with_capacity(n_params as usize);
                        for _ in 0..n_params {
                            params.push(ValType::from_byte(sr.read_u8()?)?);
                        }
                        let n_results = sr.read_var_u32()?;
                        let mut results = Vec::with_capacity(n_results as usize);
                        for _ in 0..n_results {
                            results.push(ValType::from_byte(sr.read_u8()?)?);
                        }
                        module.types.push(FuncType { params, results });
                    }
                }
                2 => {
                    // Import section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let mod_name = sr.read_string()?;
                        let field_name = sr.read_string()?;
                        let kind = sr.read_u8()?;
                        match kind {
                            0x00 => {
                                let type_idx = sr.read_var_u32()?;
                                module.func_imports.push((mod_name, field_name, type_idx));
                            }
                            0x01 => {
                                // Table import
                                let _elem_type = sr.read_u8()?;
                                let _ = sr.read_limits()?;
                            }
                            0x02 => {
                                // Memory import
                                let (min, max) = sr.read_limits()?;
                                module.memory_min_pages = module.memory_min_pages.max(min);
                                module.memory_max_pages = max;
                            }
                            0x03 => {
                                let val_type = ValType::from_byte(sr.read_u8()?)?;
                                let mutable = sr.read_u8()? != 0;
                                module.globals.push(GlobalDef {
                                    val_type,
                                    mutable,
                                    init: val_type.default_val(),
                                });
                            }
                            _ => {
                                return Err(RuntimeError::WasmDecode(format!(
                                    "unknown import kind 0x{kind:02X}"
                                )));
                            }
                        }
                    }
                }
                3 => {
                    // Function section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        module.func_type_indices.push(sr.read_var_u32()?);
                    }
                }
                4 => {
                    // Table section (parsed & skipped)
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let _elem_type = sr.read_u8()?;
                        let _ = sr.read_limits()?;
                    }
                }
                5 => {
                    // Memory section
                    let count = sr.read_var_u32()?;
                    if count > 1 {
                        return Err(RuntimeError::WasmDecode(
                            "multi-memory modules are not supported".to_string(),
                        ));
                    }
                    if count == 1 {
                        let (min, max) = sr.read_limits()?;
                        module.memory_min_pages = min;
                        module.memory_max_pages = max;
                    }
                }
                6 => {
                    // Global section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let val_type = ValType::from_byte(sr.read_u8()?)?;
                        let mutable = sr.read_u8()? != 0;
                        let init = read_const_expr(&mut sr)?;
                        module.globals.push(GlobalDef {
                            val_type,
                            mutable,
                            init,
                        });
                    }
                }
                7 => {
                    // Export section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let name = sr.read_string()?;
                        let kind = match sr.read_u8()? {
                            0x00 => ExportKind::Func,
                            0x01 => ExportKind::Table,
                            0x02 => ExportKind::Memory,
                            0x03 => ExportKind::Global,
                            other => {
                                return Err(RuntimeError::WasmDecode(format!(
                                    "unknown export kind 0x{other:02X}"
                                )));
                            }
                        };
                        let idx = sr.read_var_u32()?;
                        module.exports.insert(name, (kind, idx));
                    }
                }
                8 => {
                    // Start section
                    module.start_func = Some(sr.read_var_u32()?);
                }
                10 => {
                    // Code section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let body_len = sr.read_var_u32()? as usize;
                        let body_bytes = sr.read_bytes(body_len)?;
                        let body = decode_func_body(body_bytes)?;
                        module.bodies.push(body);
                    }
                }
                11 => {
                    // Data section
                    let count = sr.read_var_u32()?;
                    for _ in 0..count {
                        let flags = sr.read_var_u32()?;
                        if flags != 0 {
                            return Err(RuntimeError::WasmDecode(format!(
                                "only active MVP data segments (flag=0) are supported, got {flags}"
                            )));
                        }
                        let offset_val = read_const_expr(&mut sr)?;
                        let offset = offset_val.as_i32()?.cast_unsigned();
                        let len = sr.read_var_u32()? as usize;
                        let seg_bytes = sr.read_bytes(len)?.to_vec();
                        module.data_segments.push(DataSegment {
                            memory_idx: 0,
                            offset,
                            bytes: seg_bytes,
                        });
                    }
                }
                other => {
                    return Err(RuntimeError::WasmDecode(format!(
                        "unknown WASM section id {other}"
                    )));
                }
            }
        }

        if module.func_type_indices.len() != module.bodies.len() {
            return Err(RuntimeError::WasmDecode(format!(
                "function section count ({}) != code section count ({})",
                module.func_type_indices.len(),
                module.bodies.len()
            )));
        }

        Ok(module)
    }

    /// Returns the list of exported function names.
    pub fn exported_functions(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .exports
            .iter()
            .filter(|(_, (kind, _))| *kind == ExportKind::Func)
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        names
    }
}

fn read_const_expr(r: &mut BinaryReader<'_>) -> Result<WasmVal, RuntimeError> {
    let op = r.read_u8()?;
    let val = match op {
        0x41 => WasmVal::I32(r.read_var_i32()?),
        0x42 => WasmVal::I64(r.read_var_i64()?),
        0x43 => WasmVal::F32(f32::from_le_bytes(r.read_array::<4>()?)),
        0x44 => WasmVal::F64(f64::from_le_bytes(r.read_array::<8>()?)),
        other => {
            return Err(RuntimeError::WasmDecode(format!(
                "unsupported const expr opcode 0x{other:02X}"
            )));
        }
    };
    let end = r.read_u8()?;
    if end != 0x0B {
        return Err(RuntimeError::WasmDecode(format!(
            "expected end (0x0B) in const expr, got 0x{end:02X}"
        )));
    }
    Ok(val)
}

#[derive(Clone, Copy)]
enum DecodeCtrlKind {
    Block,
    Loop,
    If { else_pc: Option<usize> },
}

fn decode_func_body(bytes: &[u8]) -> Result<FuncBody, RuntimeError> {
    let mut r = BinaryReader::new(bytes);
    let local_decl_count = r.read_var_u32()?;
    let mut locals = Vec::new();
    for _ in 0..local_decl_count {
        let repeat = r.read_var_u32()?;
        let vt = ValType::from_byte(r.read_u8()?)?;
        if locals.len().saturating_add(repeat as usize) > 8192 {
            return Err(RuntimeError::WasmDecode(
                "function declares too many locals".to_string(),
            ));
        }
        for _ in 0..repeat {
            locals.push(vt);
        }
    }

    let mut instrs: Vec<Instr> = Vec::new();
    let mut ctrl_stack: Vec<(DecodeCtrlKind, usize)> = Vec::new();

    while !r.is_eof() {
        let op = r.read_u8()?;
        let pc = instrs.len();
        match op {
            0x00 => instrs.push(Instr::Unreachable),
            0x01 => instrs.push(Instr::Nop),
            0x02 => {
                let arity = read_block_arity(&mut r)?;
                ctrl_stack.push((DecodeCtrlKind::Block, pc));
                instrs.push(Instr::Block { arity, end_pc: 0 });
            }
            0x03 => {
                let arity = read_block_arity(&mut r)?;
                ctrl_stack.push((DecodeCtrlKind::Loop, pc));
                instrs.push(Instr::Loop { arity, end_pc: 0 });
            }
            0x04 => {
                let arity = read_block_arity(&mut r)?;
                ctrl_stack.push((DecodeCtrlKind::If { else_pc: None }, pc));
                instrs.push(Instr::If {
                    arity,
                    else_pc: None,
                    end_pc: 0,
                });
            }
            0x05 => {
                let Some((DecodeCtrlKind::If { else_pc }, if_pc)) = ctrl_stack.last_mut() else {
                    return Err(RuntimeError::WasmDecode(
                        "unexpected `else` without matching `if`".to_string(),
                    ));
                };
                if else_pc.is_some() {
                    return Err(RuntimeError::WasmDecode(
                        "duplicate `else` for single `if`".to_string(),
                    ));
                }
                *else_pc = Some(pc);
                if let Instr::If {
                    else_pc: ref mut ep,
                    ..
                } = instrs[*if_pc]
                {
                    *ep = Some(pc);
                }
                instrs.push(Instr::Else { end_pc: 0 });
            }
            0x0B => {
                if let Some((kind, open_pc)) = ctrl_stack.pop() {
                    match kind {
                        DecodeCtrlKind::Block => {
                            if let Instr::Block { ref mut end_pc, .. } = instrs[open_pc] {
                                *end_pc = pc;
                            }
                        }
                        DecodeCtrlKind::Loop => {
                            if let Instr::Loop { ref mut end_pc, .. } = instrs[open_pc] {
                                *end_pc = pc;
                            }
                        }
                        DecodeCtrlKind::If { else_pc } => {
                            if let Instr::If { ref mut end_pc, .. } = instrs[open_pc] {
                                *end_pc = pc;
                            }
                            if let Some(ep) = else_pc
                                && let Instr::Else { ref mut end_pc } = instrs[ep]
                            {
                                *end_pc = pc;
                            }
                        }
                    }
                    instrs.push(Instr::End);
                } else {
                    instrs.push(Instr::End);
                    break;
                }
            }
            0x0C => instrs.push(Instr::Br(r.read_var_u32()?)),
            0x0D => instrs.push(Instr::BrIf(r.read_var_u32()?)),
            0x0E => {
                let count = r.read_var_u32()? as usize;
                let mut targets = Vec::with_capacity(count);
                for _ in 0..count {
                    targets.push(r.read_var_u32()?);
                }
                let default = r.read_var_u32()?;
                instrs.push(Instr::BrTable { targets, default });
            }
            0x0F => instrs.push(Instr::Return),
            0x10 => instrs.push(Instr::Call(r.read_var_u32()?)),
            0x1A => instrs.push(Instr::Drop),
            0x1B => instrs.push(Instr::Select),

            0x20 => instrs.push(Instr::LocalGet(r.read_var_u32()?)),
            0x21 => instrs.push(Instr::LocalSet(r.read_var_u32()?)),
            0x22 => instrs.push(Instr::LocalTee(r.read_var_u32()?)),
            0x23 => instrs.push(Instr::GlobalGet(r.read_var_u32()?)),
            0x24 => instrs.push(Instr::GlobalSet(r.read_var_u32()?)),

            0x28 => instrs.push(Instr::I32Load(read_memarg_offset(&mut r)?)),
            0x29 => instrs.push(Instr::I64Load(read_memarg_offset(&mut r)?)),
            0x2C => instrs.push(Instr::I32Load8S(read_memarg_offset(&mut r)?)),
            0x2D => instrs.push(Instr::I32Load8U(read_memarg_offset(&mut r)?)),
            0x2E => instrs.push(Instr::I32Load16S(read_memarg_offset(&mut r)?)),
            0x2F => instrs.push(Instr::I32Load16U(read_memarg_offset(&mut r)?)),
            0x30 => instrs.push(Instr::I64Load8S(read_memarg_offset(&mut r)?)),
            0x31 => instrs.push(Instr::I64Load8U(read_memarg_offset(&mut r)?)),
            0x32 => instrs.push(Instr::I64Load16S(read_memarg_offset(&mut r)?)),
            0x33 => instrs.push(Instr::I64Load16U(read_memarg_offset(&mut r)?)),
            0x34 => instrs.push(Instr::I64Load32S(read_memarg_offset(&mut r)?)),
            0x35 => instrs.push(Instr::I64Load32U(read_memarg_offset(&mut r)?)),

            0x36 => instrs.push(Instr::I32Store(read_memarg_offset(&mut r)?)),
            0x37 => instrs.push(Instr::I64Store(read_memarg_offset(&mut r)?)),
            0x3A => instrs.push(Instr::I32Store8(read_memarg_offset(&mut r)?)),
            0x3B => instrs.push(Instr::I32Store16(read_memarg_offset(&mut r)?)),
            0x3C => instrs.push(Instr::I64Store8(read_memarg_offset(&mut r)?)),
            0x3D => instrs.push(Instr::I64Store16(read_memarg_offset(&mut r)?)),
            0x3E => instrs.push(Instr::I64Store32(read_memarg_offset(&mut r)?)),

            0x3F => {
                let _mem_idx = r.read_u8()?;
                instrs.push(Instr::MemorySize);
            }
            0x40 => {
                let _mem_idx = r.read_u8()?;
                instrs.push(Instr::MemoryGrow);
            }

            0x41 => instrs.push(Instr::I32Const(r.read_var_i32()?)),
            0x42 => instrs.push(Instr::I64Const(r.read_var_i64()?)),
            0x43 => instrs.push(Instr::F32Const(f32::from_le_bytes(r.read_array::<4>()?))),
            0x44 => instrs.push(Instr::F64Const(f64::from_le_bytes(r.read_array::<8>()?))),

            0x45 => instrs.push(Instr::I32Eqz),
            0x46 => instrs.push(Instr::I32Eq),
            0x47 => instrs.push(Instr::I32Ne),
            0x48 => instrs.push(Instr::I32LtS),
            0x49 => instrs.push(Instr::I32LtU),
            0x4A => instrs.push(Instr::I32GtS),
            0x4B => instrs.push(Instr::I32GtU),
            0x4C => instrs.push(Instr::I32LeS),
            0x4D => instrs.push(Instr::I32LeU),
            0x4E => instrs.push(Instr::I32GeS),
            0x4F => instrs.push(Instr::I32GeU),

            0x50 => instrs.push(Instr::I64Eqz),
            0x51 => instrs.push(Instr::I64Eq),
            0x52 => instrs.push(Instr::I64Ne),
            0x53 => instrs.push(Instr::I64LtS),
            0x54 => instrs.push(Instr::I64LtU),
            0x55 => instrs.push(Instr::I64GtS),
            0x56 => instrs.push(Instr::I64GtU),
            0x57 => instrs.push(Instr::I64LeS),
            0x58 => instrs.push(Instr::I64LeU),
            0x59 => instrs.push(Instr::I64GeS),
            0x5A => instrs.push(Instr::I64GeU),

            0x67 => instrs.push(Instr::I32Clz),
            0x68 => instrs.push(Instr::I32Ctz),
            0x69 => instrs.push(Instr::I32Popcnt),
            0x6A => instrs.push(Instr::I32Add),
            0x6B => instrs.push(Instr::I32Sub),
            0x6C => instrs.push(Instr::I32Mul),
            0x6D => instrs.push(Instr::I32DivS),
            0x6E => instrs.push(Instr::I32DivU),
            0x6F => instrs.push(Instr::I32RemS),
            0x70 => instrs.push(Instr::I32RemU),
            0x71 => instrs.push(Instr::I32And),
            0x72 => instrs.push(Instr::I32Or),
            0x73 => instrs.push(Instr::I32Xor),
            0x74 => instrs.push(Instr::I32Shl),
            0x75 => instrs.push(Instr::I32ShrS),
            0x76 => instrs.push(Instr::I32ShrU),
            0x77 => instrs.push(Instr::I32Rotl),
            0x78 => instrs.push(Instr::I32Rotr),

            0x79 => instrs.push(Instr::I64Clz),
            0x7A => instrs.push(Instr::I64Ctz),
            0x7B => instrs.push(Instr::I64Popcnt),
            0x7C => instrs.push(Instr::I64Add),
            0x7D => instrs.push(Instr::I64Sub),
            0x7E => instrs.push(Instr::I64Mul),
            0x7F => instrs.push(Instr::I64DivS),
            0x80 => instrs.push(Instr::I64DivU),
            0x81 => instrs.push(Instr::I64RemS),
            0x82 => instrs.push(Instr::I64RemU),
            0x83 => instrs.push(Instr::I64And),
            0x84 => instrs.push(Instr::I64Or),
            0x85 => instrs.push(Instr::I64Xor),
            0x86 => instrs.push(Instr::I64Shl),
            0x87 => instrs.push(Instr::I64ShrS),
            0x88 => instrs.push(Instr::I64ShrU),
            0x89 => instrs.push(Instr::I64Rotl),
            0x8A => instrs.push(Instr::I64Rotr),

            0xA7 => instrs.push(Instr::I32WrapI64),
            0xAC => instrs.push(Instr::I64ExtendI32S),
            0xAD => instrs.push(Instr::I64ExtendI32U),

            other => {
                return Err(RuntimeError::WasmDecode(format!(
                    "unsupported WASM opcode 0x{other:02X}"
                )));
            }
        }
    }

    if !ctrl_stack.is_empty() {
        return Err(RuntimeError::WasmDecode(
            "unclosed structured control block in function body".to_string(),
        ));
    }

    Ok(FuncBody { locals, instrs })
}

fn read_block_arity(r: &mut BinaryReader<'_>) -> Result<usize, RuntimeError> {
    let b = r.read_u8()?;
    if b == 0x40 {
        Ok(0)
    } else {
        let _ = ValType::from_byte(b)?;
        Ok(1)
    }
}

fn read_memarg_offset(r: &mut BinaryReader<'_>) -> Result<u32, RuntimeError> {
    let _align = r.read_var_u32()?;
    r.read_var_u32()
}

struct BinaryReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> BinaryReader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    const fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn read_u8(&mut self) -> Result<u8, RuntimeError> {
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err(RuntimeError::WasmDecode(
                "unexpected EOF while decoding WASM binary".to_string(),
            ));
        };
        self.pos += 1;
        Ok(b)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], RuntimeError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| RuntimeError::WasmDecode("length overflow".to_string()))?;
        if end > self.bytes.len() {
            return Err(RuntimeError::WasmDecode(format!(
                "unexpected EOF reading {len} bytes at offset {}",
                self.pos
            )));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], RuntimeError> {
        let slice = self.read_bytes(N)?;
        let mut arr = [0u8; N];
        arr.copy_from_slice(slice);
        Ok(arr)
    }

    fn read_var_u32(&mut self) -> Result<u32, RuntimeError> {
        let mut result = 0u32;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            result |= u32::from(b & 0x7F).checked_shl(shift).unwrap_or(0);
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(RuntimeError::WasmDecode(
            "varuint32 LEB128 exceeded 5 bytes".to_string(),
        ))
    }

    fn read_var_i32(&mut self) -> Result<i32, RuntimeError> {
        let mut result = 0i32;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            result |= i32::from(b & 0x7F).wrapping_shl(shift);
            shift += 7;
            if (b & 0x80) == 0 {
                if shift < 32 && (b & 0x40) != 0 {
                    result |= !0i32 << shift;
                }
                return Ok(result);
            }
        }
        Err(RuntimeError::WasmDecode(
            "varint32 LEB128 exceeded 5 bytes".to_string(),
        ))
    }

    fn read_var_i64(&mut self) -> Result<i64, RuntimeError> {
        let mut result = 0i64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let b = self.read_u8()?;
            result |= i64::from(b & 0x7F).wrapping_shl(shift);
            shift += 7;
            if (b & 0x80) == 0 {
                if shift < 64 && (b & 0x40) != 0 {
                    result |= !0i64 << shift;
                }
                return Ok(result);
            }
        }
        Err(RuntimeError::WasmDecode(
            "varint64 LEB128 exceeded 10 bytes".to_string(),
        ))
    }

    fn read_string(&mut self) -> Result<String, RuntimeError> {
        let len = self.read_var_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(ToString::to_string)
            .map_err(|err| RuntimeError::WasmDecode(format!("invalid UTF-8 name: {err}")))
    }

    fn read_limits(&mut self) -> Result<(u32, Option<u32>), RuntimeError> {
        let flag = self.read_u8()?;
        let min = self.read_var_u32()?;
        let max = match flag {
            0x00 => None,
            0x01 => Some(self.read_var_u32()?),
            _ => {
                return Err(RuntimeError::WasmDecode(format!(
                    "invalid limits flag 0x{flag:02X}"
                )));
            }
        };
        Ok((min, max))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelKind {
    Block,
    Loop,
}

#[derive(Clone, Copy)]
struct LabelFrame {
    kind: LabelKind,
    start_pc: usize,
    end_pc: usize,
    stack_height: usize,
    arity: usize,
}

/// Instantiated, fuel-metered, memory-bounded WASM sandbox instance.
pub struct WasmInstance {
    plugin_id: PluginId,
    module: WasmModule,
    limits: SandboxLimits,
    memory: Vec<u8>,
    globals: Vec<WasmVal>,
    fuel_remaining: u64,
    call_depth: usize,
}

impl WasmInstance {
    /// Instantiates `module` inside strict memory & fuel bounds and initializes active data segments.
    pub fn instantiate(
        plugin_id: PluginId,
        module: WasmModule,
        limits: SandboxLimits,
        bridge: &mut PluginHostBridge,
    ) -> Result<Self, RuntimeError> {
        let limits = limits.clamped();
        let initial_pages = module.memory_min_pages.max(1);
        if initial_pages > limits.max_memory_pages {
            return Err(RuntimeError::WasmTrap(format!(
                "module requests {initial_pages} memory pages, exceeding sandbox cap of {}",
                limits.max_memory_pages
            )));
        }
        let mem_size = (initial_pages as usize) * WASM_PAGE_SIZE;
        let mut memory = vec![0u8; mem_size];

        for seg in &module.data_segments {
            let start = seg.offset as usize;
            let end = start.checked_add(seg.bytes.len()).ok_or_else(|| {
                RuntimeError::MemoryOutOfBounds {
                    plugin_id: plugin_id.clone(),
                    offset: start,
                    len: seg.bytes.len(),
                    memory_size: mem_size,
                }
            })?;
            if end > mem_size {
                return Err(RuntimeError::MemoryOutOfBounds {
                    plugin_id,
                    offset: start,
                    len: seg.bytes.len(),
                    memory_size: mem_size,
                });
            }
            memory[start..end].copy_from_slice(&seg.bytes);
        }

        let globals = module.globals.iter().map(|g| g.init).collect();
        let start_func = module.start_func;

        let mut instance = Self {
            plugin_id,
            module,
            limits,
            memory,
            globals,
            fuel_remaining: limits.max_fuel,
            call_depth: 0,
        };

        if let Some(start_idx) = start_func {
            let _ = instance.call_func_index(start_idx, &[], bridge)?;
        }

        Ok(instance)
    }

    /// Returns `true` if the module exports a function named `name`.
    pub fn has_export(&self, name: &str) -> bool {
        matches!(self.module.exports.get(name), Some((ExportKind::Func, _)))
    }

    /// Returns remaining fuel from the most recent invocation.
    pub const fn fuel_remaining(&self) -> u64 {
        self.fuel_remaining
    }

    /// Returns a read-only view of the sandbox linear memory.
    pub fn memory(&self) -> &[u8] {
        &self.memory
    }

    /// Invokes an exported WASM function with fresh per-call fuel budget.
    pub fn call_export(
        &mut self,
        name: &str,
        args: &[WasmVal],
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<WasmVal>, RuntimeError> {
        let Some(&(ExportKind::Func, func_idx)) = self.module.exports.get(name) else {
            return Err(RuntimeError::WasmTrap(format!(
                "exported WASM function '{name}' not found"
            )));
        };
        self.fuel_remaining = self.limits.max_fuel;
        self.call_depth = 0;
        self.call_func_index(func_idx, args, bridge)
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

    fn call_func_index(
        &mut self,
        func_idx: u32,
        args: &[WasmVal],
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<WasmVal>, RuntimeError> {
        let import_count = u32::try_from(self.module.func_imports.len()).map_err(|_| {
            RuntimeError::WasmTrap("imported function count exceeds u32 range".to_string())
        })?;
        if func_idx < import_count {
            let (ref mod_name, ref field_name, _) = self.module.func_imports[func_idx as usize];
            let mod_name = mod_name.clone();
            let field_name = field_name.clone();
            return self.invoke_host_import(&mod_name, &field_name, args, bridge);
        }

        if self.call_depth >= self.limits.max_call_depth {
            return Err(RuntimeError::CallDepthExceeded {
                plugin_id: self.plugin_id.clone(),
                limit: self.limits.max_call_depth,
            });
        }

        let local_idx = (func_idx - import_count) as usize;
        let type_idx = *self
            .module
            .func_type_indices
            .get(local_idx)
            .ok_or_else(|| {
                RuntimeError::WasmTrap(format!("function index {func_idx} out of range"))
            })? as usize;
        let func_type = self
            .module
            .types
            .get(type_idx)
            .ok_or_else(|| RuntimeError::WasmTrap(format!("type index {type_idx} out of range")))?
            .clone();

        if args.len() != func_type.params.len() {
            return Err(RuntimeError::WasmTrap(format!(
                "function {func_idx} expected {} args, got {}",
                func_type.params.len(),
                args.len()
            )));
        }

        let body = self.module.bodies[local_idx].clone();
        let mut locals = Vec::with_capacity(args.len() + body.locals.len());
        locals.extend_from_slice(args);
        for vt in &body.locals {
            locals.push(vt.default_val());
        }

        self.call_depth += 1;
        let outcome = self.execute_body(&body.instrs, &mut locals, func_type.results.len(), bridge);
        self.call_depth -= 1;
        outcome
    }

    fn execute_body(
        &mut self,
        instrs: &[Instr],
        locals: &mut [WasmVal],
        result_arity: usize,
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<WasmVal>, RuntimeError> {
        let mut stack: Vec<WasmVal> = Vec::with_capacity(64);
        let mut labels: Vec<LabelFrame> = Vec::with_capacity(16);
        let mut pc: usize = 0;

        while pc < instrs.len() {
            self.consume_fuel()?;
            if stack.len() > self.limits.max_stack_depth {
                return Err(RuntimeError::WasmTrap(
                    "operand stack limit exceeded".to_string(),
                ));
            }

            match &instrs[pc] {
                Instr::Unreachable => {
                    return Err(RuntimeError::WasmTrap("unreachable executed".to_string()));
                }
                Instr::Nop => pc += 1,
                Instr::Block { arity, end_pc } => {
                    labels.push(LabelFrame {
                        kind: LabelKind::Block,
                        start_pc: pc,
                        end_pc: *end_pc,
                        stack_height: stack.len(),
                        arity: *arity,
                    });
                    pc += 1;
                }
                Instr::Loop { arity, end_pc } => {
                    labels.push(LabelFrame {
                        kind: LabelKind::Loop,
                        start_pc: pc,
                        end_pc: *end_pc,
                        stack_height: stack.len(),
                        arity: *arity,
                    });
                    pc += 1;
                }
                Instr::If {
                    arity,
                    else_pc,
                    end_pc,
                } => {
                    let cond = pop_val(&mut stack)?.as_i32()?;
                    if cond != 0 {
                        labels.push(LabelFrame {
                            kind: LabelKind::Block,
                            start_pc: pc,
                            end_pc: *end_pc,
                            stack_height: stack.len(),
                            arity: *arity,
                        });
                        pc += 1;
                    } else if let Some(ep) = *else_pc {
                        labels.push(LabelFrame {
                            kind: LabelKind::Block,
                            start_pc: pc,
                            end_pc: *end_pc,
                            stack_height: stack.len(),
                            arity: *arity,
                        });
                        pc = ep + 1;
                    } else {
                        pc = *end_pc + 1;
                    }
                }
                Instr::Else { end_pc } => {
                    // Reached the end of the `then` branch; exit the `if` block.
                    labels.pop();
                    pc = *end_pc + 1;
                }
                Instr::End => {
                    if labels.pop().is_some() {
                        pc += 1;
                    } else {
                        break;
                    }
                }
                Instr::Br(depth) => {
                    if let Some(next_pc) = perform_branch(*depth as usize, &mut labels, &mut stack)?
                    {
                        pc = next_pc;
                    } else {
                        break;
                    }
                }
                Instr::BrIf(depth) => {
                    let cond = pop_val(&mut stack)?.as_i32()?;
                    if cond != 0 {
                        if let Some(next_pc) =
                            perform_branch(*depth as usize, &mut labels, &mut stack)?
                        {
                            pc = next_pc;
                        } else {
                            break;
                        }
                    } else {
                        pc += 1;
                    }
                }
                Instr::BrTable { targets, default } => {
                    let idx = pop_val(&mut stack)?.as_i32()?.cast_unsigned() as usize;
                    let depth = targets.get(idx).copied().unwrap_or(*default) as usize;
                    if let Some(next_pc) = perform_branch(depth, &mut labels, &mut stack)? {
                        pc = next_pc;
                    } else {
                        break;
                    }
                }
                Instr::Return => break,
                Instr::Call(callee_idx) => {
                    let callee_type = self.func_type_for(*callee_idx)?.clone();
                    let n_params = callee_type.params.len();
                    if stack.len() < n_params {
                        return Err(RuntimeError::WasmTrap(
                            "stack underflow before call".to_string(),
                        ));
                    }
                    let split_at = stack.len() - n_params;
                    let call_args: Vec<WasmVal> = stack.drain(split_at..).collect();
                    let results = self.call_func_index(*callee_idx, &call_args, bridge)?;
                    stack.extend(results);
                    pc += 1;
                }
                Instr::Drop => {
                    let _ = pop_val(&mut stack)?;
                    pc += 1;
                }
                Instr::Select => {
                    let cond = pop_val(&mut stack)?.as_i32()?;
                    let val2 = pop_val(&mut stack)?;
                    let val1 = pop_val(&mut stack)?;
                    stack.push(if cond != 0 { val1 } else { val2 });
                    pc += 1;
                }

                Instr::LocalGet(idx) => {
                    let v = *locals.get(*idx as usize).ok_or_else(|| {
                        RuntimeError::WasmTrap(format!("local.get {idx} out of range"))
                    })?;
                    stack.push(v);
                    pc += 1;
                }
                Instr::LocalSet(idx) => {
                    let v = pop_val(&mut stack)?;
                    let slot = locals.get_mut(*idx as usize).ok_or_else(|| {
                        RuntimeError::WasmTrap(format!("local.set {idx} out of range"))
                    })?;
                    *slot = v;
                    pc += 1;
                }
                Instr::LocalTee(idx) => {
                    let v = *stack.last().ok_or_else(|| {
                        RuntimeError::WasmTrap("stack underflow in local.tee".to_string())
                    })?;
                    let slot = locals.get_mut(*idx as usize).ok_or_else(|| {
                        RuntimeError::WasmTrap(format!("local.tee {idx} out of range"))
                    })?;
                    *slot = v;
                    pc += 1;
                }
                Instr::GlobalGet(idx) => {
                    let v = *self.globals.get(*idx as usize).ok_or_else(|| {
                        RuntimeError::WasmTrap(format!("global.get {idx} out of range"))
                    })?;
                    stack.push(v);
                    pc += 1;
                }
                Instr::GlobalSet(idx) => {
                    let v = pop_val(&mut stack)?;
                    let def = self.module.globals.get(*idx as usize).ok_or_else(|| {
                        RuntimeError::WasmTrap(format!("global.set {idx} out of range"))
                    })?;
                    if !def.mutable {
                        return Err(RuntimeError::WasmTrap(format!("global {idx} is immutable")));
                    }
                    self.globals[*idx as usize] = v;
                    pc += 1;
                }

                Instr::I32Load(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 4)?;
                    let bytes = &self.memory[addr..addr + 4];
                    stack.push(WasmVal::I32(i32::from_le_bytes([
                        bytes[0], bytes[1], bytes[2], bytes[3],
                    ])));
                    pc += 1;
                }
                Instr::I64Load(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 8)?;
                    let mut buf = [0u8; 8];
                    buf.copy_from_slice(&self.memory[addr..addr + 8]);
                    stack.push(WasmVal::I64(i64::from_le_bytes(buf)));
                    pc += 1;
                }
                Instr::I32Load8S(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    stack.push(WasmVal::I32(i32::from(self.memory[addr].cast_signed())));
                    pc += 1;
                }
                Instr::I32Load8U(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    stack.push(WasmVal::I32(i32::from(self.memory[addr])));
                    pc += 1;
                }
                Instr::I32Load16S(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    let v = i16::from_le_bytes([self.memory[addr], self.memory[addr + 1]]);
                    stack.push(WasmVal::I32(i32::from(v)));
                    pc += 1;
                }
                Instr::I32Load16U(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    let v = u16::from_le_bytes([self.memory[addr], self.memory[addr + 1]]);
                    stack.push(WasmVal::I32(i32::from(v)));
                    pc += 1;
                }
                Instr::I64Load8S(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    stack.push(WasmVal::I64(i64::from(self.memory[addr].cast_signed())));
                    pc += 1;
                }
                Instr::I64Load8U(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    stack.push(WasmVal::I64(i64::from(self.memory[addr])));
                    pc += 1;
                }
                Instr::I64Load16S(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    let v = i16::from_le_bytes([self.memory[addr], self.memory[addr + 1]]);
                    stack.push(WasmVal::I64(i64::from(v)));
                    pc += 1;
                }
                Instr::I64Load16U(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    let v = u16::from_le_bytes([self.memory[addr], self.memory[addr + 1]]);
                    stack.push(WasmVal::I64(i64::from(v)));
                    pc += 1;
                }
                Instr::I64Load32S(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 4)?;
                    let v = i32::from_le_bytes([
                        self.memory[addr],
                        self.memory[addr + 1],
                        self.memory[addr + 2],
                        self.memory[addr + 3],
                    ]);
                    stack.push(WasmVal::I64(i64::from(v)));
                    pc += 1;
                }
                Instr::I64Load32U(off) => {
                    let addr = self.effective_addr(&mut stack, *off, 4)?;
                    let v = u32::from_le_bytes([
                        self.memory[addr],
                        self.memory[addr + 1],
                        self.memory[addr + 2],
                        self.memory[addr + 3],
                    ]);
                    stack.push(WasmVal::I64(i64::from(v)));
                    pc += 1;
                }

                Instr::I32Store(off) => {
                    let val = pop_val(&mut stack)?.as_i32()?;
                    let addr = self.effective_addr(&mut stack, *off, 4)?;
                    self.memory[addr..addr + 4].copy_from_slice(&val.to_le_bytes());
                    pc += 1;
                }
                Instr::I64Store(off) => {
                    let val = pop_val(&mut stack)?.as_i64()?;
                    let addr = self.effective_addr(&mut stack, *off, 8)?;
                    self.memory[addr..addr + 8].copy_from_slice(&val.to_le_bytes());
                    pc += 1;
                }
                Instr::I32Store8(off) => {
                    let val = pop_val(&mut stack)?.as_i32()?;
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    self.memory[addr] = val.to_le_bytes()[0];
                    pc += 1;
                }
                Instr::I32Store16(off) => {
                    let val = pop_val(&mut stack)?.as_i32()?;
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    self.memory[addr..addr + 2].copy_from_slice(&val.to_le_bytes()[..2]);
                    pc += 1;
                }
                Instr::I64Store8(off) => {
                    let val = pop_val(&mut stack)?.as_i64()?;
                    let addr = self.effective_addr(&mut stack, *off, 1)?;
                    self.memory[addr] = val.to_le_bytes()[0];
                    pc += 1;
                }
                Instr::I64Store16(off) => {
                    let val = pop_val(&mut stack)?.as_i64()?;
                    let addr = self.effective_addr(&mut stack, *off, 2)?;
                    self.memory[addr..addr + 2].copy_from_slice(&val.to_le_bytes()[..2]);
                    pc += 1;
                }
                Instr::I64Store32(off) => {
                    let val = pop_val(&mut stack)?.as_i64()?;
                    let addr = self.effective_addr(&mut stack, *off, 4)?;
                    self.memory[addr..addr + 4].copy_from_slice(&val.to_le_bytes()[..4]);
                    pc += 1;
                }

                Instr::MemorySize => {
                    let pages =
                        i32::try_from(self.memory.len() / WASM_PAGE_SIZE).map_err(|_| {
                            RuntimeError::WasmTrap(
                                "linear memory page count exceeds i32 range".to_string(),
                            )
                        })?;
                    stack.push(WasmVal::I32(pages));
                    pc += 1;
                }
                Instr::MemoryGrow => {
                    let delta = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    let cur_pages =
                        u32::try_from(self.memory.len() / WASM_PAGE_SIZE).map_err(|_| {
                            RuntimeError::WasmTrap(
                                "linear memory page count exceeds u32 range".to_string(),
                            )
                        })?;
                    let cap = self
                        .module
                        .memory_max_pages
                        .map_or(self.limits.max_memory_pages, |m| {
                            m.min(self.limits.max_memory_pages)
                        });
                    if let Some(new_pages) = cur_pages.checked_add(delta)
                        && new_pages <= cap
                    {
                        self.memory.resize((new_pages as usize) * WASM_PAGE_SIZE, 0);
                        stack.push(WasmVal::I32(cur_pages.cast_signed()));
                    } else {
                        stack.push(WasmVal::I32(-1));
                    }
                    pc += 1;
                }

                Instr::I32Const(v) => {
                    stack.push(WasmVal::I32(*v));
                    pc += 1;
                }
                Instr::I64Const(v) => {
                    stack.push(WasmVal::I64(*v));
                    pc += 1;
                }
                Instr::F32Const(v) => {
                    stack.push(WasmVal::F32(*v));
                    pc += 1;
                }
                Instr::F64Const(v) => {
                    stack.push(WasmVal::F64(*v));
                    pc += 1;
                }

                // i32 comparisons
                Instr::I32Eqz => {
                    let a = pop_val(&mut stack)?.as_i32()?;
                    stack.push(WasmVal::I32(i32::from(a == 0)));
                    pc += 1;
                }
                Instr::I32Eq => {
                    bin_i32_cmp(&mut stack, |a, b| a == b)?;
                    pc += 1;
                }
                Instr::I32Ne => {
                    bin_i32_cmp(&mut stack, |a, b| a != b)?;
                    pc += 1;
                }
                Instr::I32LtS => {
                    bin_i32_cmp(&mut stack, |a, b| a < b)?;
                    pc += 1;
                }
                Instr::I32LtU => {
                    bin_i32_cmp(&mut stack, |a, b| a.cast_unsigned() < b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I32GtS => {
                    bin_i32_cmp(&mut stack, |a, b| a > b)?;
                    pc += 1;
                }
                Instr::I32GtU => {
                    bin_i32_cmp(&mut stack, |a, b| a.cast_unsigned() > b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I32LeS => {
                    bin_i32_cmp(&mut stack, |a, b| a <= b)?;
                    pc += 1;
                }
                Instr::I32LeU => {
                    bin_i32_cmp(&mut stack, |a, b| a.cast_unsigned() <= b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I32GeS => {
                    bin_i32_cmp(&mut stack, |a, b| a >= b)?;
                    pc += 1;
                }
                Instr::I32GeU => {
                    bin_i32_cmp(&mut stack, |a, b| a.cast_unsigned() >= b.cast_unsigned())?;
                    pc += 1;
                }

                // i64 comparisons
                Instr::I64Eqz => {
                    let a = pop_val(&mut stack)?.as_i64()?;
                    stack.push(WasmVal::I32(i32::from(a == 0)));
                    pc += 1;
                }
                Instr::I64Eq => {
                    bin_i64_cmp(&mut stack, |a, b| a == b)?;
                    pc += 1;
                }
                Instr::I64Ne => {
                    bin_i64_cmp(&mut stack, |a, b| a != b)?;
                    pc += 1;
                }
                Instr::I64LtS => {
                    bin_i64_cmp(&mut stack, |a, b| a < b)?;
                    pc += 1;
                }
                Instr::I64LtU => {
                    bin_i64_cmp(&mut stack, |a, b| a.cast_unsigned() < b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I64GtS => {
                    bin_i64_cmp(&mut stack, |a, b| a > b)?;
                    pc += 1;
                }
                Instr::I64GtU => {
                    bin_i64_cmp(&mut stack, |a, b| a.cast_unsigned() > b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I64LeS => {
                    bin_i64_cmp(&mut stack, |a, b| a <= b)?;
                    pc += 1;
                }
                Instr::I64LeU => {
                    bin_i64_cmp(&mut stack, |a, b| a.cast_unsigned() <= b.cast_unsigned())?;
                    pc += 1;
                }
                Instr::I64GeS => {
                    bin_i64_cmp(&mut stack, |a, b| a >= b)?;
                    pc += 1;
                }
                Instr::I64GeU => {
                    bin_i64_cmp(&mut stack, |a, b| a.cast_unsigned() >= b.cast_unsigned())?;
                    pc += 1;
                }

                // i32 arithmetic & bitwise
                Instr::I32Clz => {
                    let a = pop_val(&mut stack)?.as_i32()?;
                    stack.push(WasmVal::I32(a.leading_zeros().cast_signed()));
                    pc += 1;
                }
                Instr::I32Ctz => {
                    let a = pop_val(&mut stack)?.as_i32()?;
                    stack.push(WasmVal::I32(a.trailing_zeros().cast_signed()));
                    pc += 1;
                }
                Instr::I32Popcnt => {
                    let a = pop_val(&mut stack)?.as_i32()?;
                    stack.push(WasmVal::I32(a.count_ones().cast_signed()));
                    pc += 1;
                }
                Instr::I32Add => {
                    bin_i32(&mut stack, i32::wrapping_add)?;
                    pc += 1;
                }
                Instr::I32Sub => {
                    bin_i32(&mut stack, i32::wrapping_sub)?;
                    pc += 1;
                }
                Instr::I32Mul => {
                    bin_i32(&mut stack, i32::wrapping_mul)?;
                    pc += 1;
                }
                Instr::I32DivS => {
                    let b = pop_val(&mut stack)?.as_i32()?;
                    let a = pop_val(&mut stack)?.as_i32()?;
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    if a == i32::MIN && b == -1 {
                        return Err(RuntimeError::WasmTrap("integer overflow".to_string()));
                    }
                    stack.push(WasmVal::I32(a.wrapping_div(b)));
                    pc += 1;
                }
                Instr::I32DivU => {
                    let b = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    let a = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I32((a / b).cast_signed()));
                    pc += 1;
                }
                Instr::I32RemS => {
                    let b = pop_val(&mut stack)?.as_i32()?;
                    let a = pop_val(&mut stack)?.as_i32()?;
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I32(if a == i32::MIN && b == -1 {
                        0
                    } else {
                        a.wrapping_rem(b)
                    }));
                    pc += 1;
                }
                Instr::I32RemU => {
                    let b = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    let a = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I32((a % b).cast_signed()));
                    pc += 1;
                }
                Instr::I32And => {
                    bin_i32(&mut stack, |a, b| a & b)?;
                    pc += 1;
                }
                Instr::I32Or => {
                    bin_i32(&mut stack, |a, b| a | b)?;
                    pc += 1;
                }
                Instr::I32Xor => {
                    bin_i32(&mut stack, |a, b| a ^ b)?;
                    pc += 1;
                }
                Instr::I32Shl => {
                    bin_i32(&mut stack, |a, b| a.wrapping_shl(b.cast_unsigned()))?;
                    pc += 1;
                }
                Instr::I32ShrS => {
                    bin_i32(&mut stack, |a, b| a.wrapping_shr(b.cast_unsigned()))?;
                    pc += 1;
                }
                Instr::I32ShrU => {
                    bin_i32(&mut stack, |a, b| {
                        a.cast_unsigned()
                            .wrapping_shr(b.cast_unsigned())
                            .cast_signed()
                    })?;
                    pc += 1;
                }
                Instr::I32Rotl => {
                    bin_i32(&mut stack, |a, b| a.rotate_left(b.cast_unsigned()))?;
                    pc += 1;
                }
                Instr::I32Rotr => {
                    bin_i32(&mut stack, |a, b| a.rotate_right(b.cast_unsigned()))?;
                    pc += 1;
                }

                // i64 arithmetic & bitwise
                Instr::I64Clz => {
                    let a = pop_val(&mut stack)?.as_i64()?;
                    stack.push(WasmVal::I64(i64::from(a.leading_zeros())));
                    pc += 1;
                }
                Instr::I64Ctz => {
                    let a = pop_val(&mut stack)?.as_i64()?;
                    stack.push(WasmVal::I64(i64::from(a.trailing_zeros())));
                    pc += 1;
                }
                Instr::I64Popcnt => {
                    let a = pop_val(&mut stack)?.as_i64()?;
                    stack.push(WasmVal::I64(i64::from(a.count_ones())));
                    pc += 1;
                }
                Instr::I64Add => {
                    bin_i64(&mut stack, i64::wrapping_add)?;
                    pc += 1;
                }
                Instr::I64Sub => {
                    bin_i64(&mut stack, i64::wrapping_sub)?;
                    pc += 1;
                }
                Instr::I64Mul => {
                    bin_i64(&mut stack, i64::wrapping_mul)?;
                    pc += 1;
                }
                Instr::I64DivS => {
                    let b = pop_val(&mut stack)?.as_i64()?;
                    let a = pop_val(&mut stack)?.as_i64()?;
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    if a == i64::MIN && b == -1 {
                        return Err(RuntimeError::WasmTrap("integer overflow".to_string()));
                    }
                    stack.push(WasmVal::I64(a.wrapping_div(b)));
                    pc += 1;
                }
                Instr::I64DivU => {
                    let b = pop_val(&mut stack)?.as_i64()?.cast_unsigned();
                    let a = pop_val(&mut stack)?.as_i64()?.cast_unsigned();
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I64((a / b).cast_signed()));
                    pc += 1;
                }
                Instr::I64RemS => {
                    let b = pop_val(&mut stack)?.as_i64()?;
                    let a = pop_val(&mut stack)?.as_i64()?;
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I64(if a == i64::MIN && b == -1 {
                        0
                    } else {
                        a.wrapping_rem(b)
                    }));
                    pc += 1;
                }
                Instr::I64RemU => {
                    let b = pop_val(&mut stack)?.as_i64()?.cast_unsigned();
                    let a = pop_val(&mut stack)?.as_i64()?.cast_unsigned();
                    if b == 0 {
                        return Err(RuntimeError::WasmTrap("integer divide by zero".to_string()));
                    }
                    stack.push(WasmVal::I64((a % b).cast_signed()));
                    pc += 1;
                }
                Instr::I64And => {
                    bin_i64(&mut stack, |a, b| a & b)?;
                    pc += 1;
                }
                Instr::I64Or => {
                    bin_i64(&mut stack, |a, b| a | b)?;
                    pc += 1;
                }
                Instr::I64Xor => {
                    bin_i64(&mut stack, |a, b| a ^ b)?;
                    pc += 1;
                }
                Instr::I64Shl => {
                    bin_i64(&mut stack, |a, b| a.wrapping_shl(wasm_i64_shift(b)))?;
                    pc += 1;
                }
                Instr::I64ShrS => {
                    bin_i64(&mut stack, |a, b| a.wrapping_shr(wasm_i64_shift(b)))?;
                    pc += 1;
                }
                Instr::I64ShrU => {
                    bin_i64(&mut stack, |a, b| {
                        a.cast_unsigned()
                            .wrapping_shr(wasm_i64_shift(b))
                            .cast_signed()
                    })?;
                    pc += 1;
                }
                Instr::I64Rotl => {
                    bin_i64(&mut stack, |a, b| a.rotate_left(wasm_i64_shift(b)))?;
                    pc += 1;
                }
                Instr::I64Rotr => {
                    bin_i64(&mut stack, |a, b| a.rotate_right(wasm_i64_shift(b)))?;
                    pc += 1;
                }

                Instr::I32WrapI64 => {
                    let a = pop_val(&mut stack)?.as_i64()?;
                    let bytes = a.to_le_bytes();
                    stack.push(WasmVal::I32(i32::from_le_bytes([
                        bytes[0], bytes[1], bytes[2], bytes[3],
                    ])));
                    pc += 1;
                }
                Instr::I64ExtendI32S => {
                    let a = pop_val(&mut stack)?.as_i32()?;
                    stack.push(WasmVal::I64(i64::from(a)));
                    pc += 1;
                }
                Instr::I64ExtendI32U => {
                    let a = pop_val(&mut stack)?.as_i32()?.cast_unsigned();
                    stack.push(WasmVal::I64(i64::from(a)));
                    pc += 1;
                }
            }
        }

        if result_arity == 0 {
            Ok(Vec::new())
        } else if stack.len() >= result_arity {
            let start = stack.len() - result_arity;
            Ok(stack.drain(start..).collect())
        } else {
            Err(RuntimeError::WasmTrap(format!(
                "function expected {result_arity} return values, stack has {}",
                stack.len()
            )))
        }
    }

    fn func_type_for(&self, func_idx: u32) -> Result<&FuncType, RuntimeError> {
        let import_count = u32::try_from(self.module.func_imports.len()).map_err(|_| {
            RuntimeError::WasmTrap("imported function count exceeds u32 range".to_string())
        })?;
        let type_idx = if func_idx < import_count {
            self.module.func_imports[func_idx as usize].2 as usize
        } else {
            let local_idx = (func_idx - import_count) as usize;
            *self
                .module
                .func_type_indices
                .get(local_idx)
                .ok_or_else(|| {
                    RuntimeError::WasmTrap(format!("function index {func_idx} out of range"))
                })? as usize
        };
        self.module
            .types
            .get(type_idx)
            .ok_or_else(|| RuntimeError::WasmTrap(format!("type index {type_idx} out of range")))
    }

    fn effective_addr(
        &self,
        stack: &mut Vec<WasmVal>,
        offset: u32,
        width: usize,
    ) -> Result<usize, RuntimeError> {
        let base = pop_val(stack)?.as_i32()?.cast_unsigned() as usize;
        let addr =
            base.checked_add(offset as usize)
                .ok_or_else(|| RuntimeError::MemoryOutOfBounds {
                    plugin_id: self.plugin_id.clone(),
                    offset: base,
                    len: width,
                    memory_size: self.memory.len(),
                })?;
        let end = addr
            .checked_add(width)
            .ok_or_else(|| RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: addr,
                len: width,
                memory_size: self.memory.len(),
            })?;
        if end > self.memory.len() {
            return Err(RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: addr,
                len: width,
                memory_size: self.memory.len(),
            });
        }
        Ok(addr)
    }

    fn read_mem_str(&self, ptr: i32, len: i32) -> Result<String, RuntimeError> {
        let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
            return Err(RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: usize::try_from(ptr).unwrap_or(0),
                len: usize::try_from(len).unwrap_or(0),
                memory_size: self.memory.len(),
            });
        };
        if byte_len > self.limits.max_string_bytes {
            return Err(RuntimeError::WasmTrap(format!(
                "string length {byte_len} exceeds sandbox limit {}",
                self.limits.max_string_bytes
            )));
        }
        let end = start
            .checked_add(byte_len)
            .ok_or_else(|| RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: start,
                len: byte_len,
                memory_size: self.memory.len(),
            })?;
        if end > self.memory.len() {
            return Err(RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: start,
                len: byte_len,
                memory_size: self.memory.len(),
            });
        }
        std::str::from_utf8(&self.memory[start..end])
            .map(ToString::to_string)
            .map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid UTF-8 string in WASM memory: {err}"))
            })
    }

    fn invoke_host_import(
        &mut self,
        module: &str,
        name: &str,
        args: &[WasmVal],
        bridge: &mut PluginHostBridge,
    ) -> Result<Vec<WasmVal>, RuntimeError> {
        if module != "pawsh" {
            return Err(RuntimeError::WasmTrap(format!(
                "unsupported import module '{module}.{name}' (only 'pawsh' host imports are permitted)"
            )));
        }

        let res_i32 = match name {
            "log" => {
                if args.len() != 3 {
                    return Err(RuntimeError::WasmTrap(
                        "pawsh.log expects (level: i32, ptr: i32, len: i32)".to_string(),
                    ));
                }
                let level = match args[0].as_i32()? {
                    0 => "trace",
                    1 => "debug",
                    3 => "warn",
                    4 => "error",
                    _ => "info",
                };
                let msg = self.read_mem_str(args[1].as_i32()?, args[2].as_i32()?)?;
                bridge.log(level, msg);
                0
            }
            "register_command" => {
                let json = self.read_ptr_len_arg(args, "pawsh.register_command")?;
                bridge.register_command_json(&json)?;
                0
            }
            "register_keybinding" => {
                let json = self.read_ptr_len_arg(args, "pawsh.register_keybinding")?;
                bridge.register_keybinding_json(&json)?;
                0
            }
            "set_status_segment" => {
                let json = self.read_ptr_len_arg(args, "pawsh.set_status_segment")?;
                bridge.set_status_segment_json(&json)?;
                0
            }
            "add_highlight_rule" => {
                let json = self.read_ptr_len_arg(args, "pawsh.add_highlight_rule")?;
                bridge.add_highlight_rule_json(&json)?;
                0
            }
            "register_quick_connect" => {
                let json = self.read_ptr_len_arg(args, "pawsh.register_quick_connect")?;
                bridge.register_quick_connect_json(&json)?;
                0
            }
            "on_session_event" => {
                let json = self.read_ptr_len_arg(args, "pawsh.on_session_event")?;
                bridge.on_session_event_json(&json)?;
                0
            }
            "define_setting" => {
                let json = self.read_ptr_len_arg(args, "pawsh.define_setting")?;
                bridge.define_setting_json(&json)?;
                0
            }
            "emit_toast" => {
                let json = self.read_ptr_len_arg(args, "pawsh.emit_toast")?;
                bridge.emit_toast_json(&json)?;
                0
            }
            "read_event_json" => {
                if args.len() != 2 {
                    return Err(RuntimeError::WasmTrap(
                        "pawsh.read_event_json expects (dst_ptr: i32, max_len: i32)".to_string(),
                    ));
                }
                let src_bytes = bridge.event_json().as_bytes().to_vec();
                self.write_mem_bytes(
                    args[0].as_i32()?,
                    args[1].as_i32()?,
                    &src_bytes,
                    "read_event_json",
                )?
            }
            "write_result_json" => {
                let json = self.read_ptr_len_arg(args, "pawsh.write_result_json")?;
                bridge.write_result_json(json);
                0
            }
            "i18n_locale" => {
                if args.len() != 2 {
                    return Err(RuntimeError::WasmTrap(
                        "pawsh.i18n_locale expects (dst_ptr: i32, max_len: i32)".to_string(),
                    ));
                }
                let tag = bridge.i18n_locale().as_bytes();
                self.write_mem_bytes(args[0].as_i32()?, args[1].as_i32()?, tag, "i18n_locale")?
            }
            "i18n_t" => {
                if args.len() != 4 {
                    return Err(RuntimeError::WasmTrap(
                        "pawsh.i18n_t expects (key_ptr: i32, key_len: i32, dst_ptr: i32, max_len: i32)"
                            .to_string(),
                    ));
                }
                let key = self.read_mem_str(args[0].as_i32()?, args[1].as_i32()?)?;
                let translated = bridge.i18n_t(&key);
                self.write_mem_bytes(
                    args[2].as_i32()?,
                    args[3].as_i32()?,
                    translated.as_bytes(),
                    "i18n_t",
                )?
            }
            "i18n_register" => {
                let json = self.read_ptr_len_arg(args, "pawsh.i18n_register")?;
                bridge.i18n_register_json(&json)?;
                0
            }
            unknown => {
                return Err(RuntimeError::WasmTrap(format!(
                    "unknown pawsh host import '{unknown}'"
                )));
            }
        };

        Ok(vec![WasmVal::I32(res_i32)])
    }

    fn write_mem_bytes(
        &mut self,
        dst: i32,
        max_len: i32,
        src_bytes: &[u8],
        api_name: &str,
    ) -> Result<i32, RuntimeError> {
        let (Ok(dst_start), Ok(cap)) = (usize::try_from(dst), usize::try_from(max_len)) else {
            return Err(RuntimeError::InvalidArgument(format!(
                "negative pointer or length in {api_name}"
            )));
        };
        let dst_end =
            dst_start
                .checked_add(cap)
                .ok_or_else(|| RuntimeError::MemoryOutOfBounds {
                    plugin_id: self.plugin_id.clone(),
                    offset: dst_start,
                    len: cap,
                    memory_size: self.memory.len(),
                })?;
        if dst_end > self.memory.len() {
            return Err(RuntimeError::MemoryOutOfBounds {
                plugin_id: self.plugin_id.clone(),
                offset: dst_start,
                len: cap,
                memory_size: self.memory.len(),
            });
        }
        let src_len = i32::try_from(src_bytes.len()).map_err(|_| {
            RuntimeError::WasmTrap(format!("payload length exceeds i32 range in {api_name}"))
        })?;
        if src_bytes.len() > cap {
            Ok(-src_len)
        } else {
            self.memory[dst_start..dst_start + src_bytes.len()].copy_from_slice(src_bytes);
            Ok(src_len)
        }
    }

    fn read_ptr_len_arg(&self, args: &[WasmVal], api_name: &str) -> Result<String, RuntimeError> {
        if args.len() != 2 {
            return Err(RuntimeError::WasmTrap(format!(
                "{api_name} expects (ptr: i32, len: i32)"
            )));
        }
        self.read_mem_str(args[0].as_i32()?, args[1].as_i32()?)
    }
}

fn pop_val(stack: &mut Vec<WasmVal>) -> Result<WasmVal, RuntimeError> {
    stack
        .pop()
        .ok_or_else(|| RuntimeError::WasmTrap("operand stack underflow".to_string()))
}

fn perform_branch(
    depth: usize,
    labels: &mut Vec<LabelFrame>,
    stack: &mut Vec<WasmVal>,
) -> Result<Option<usize>, RuntimeError> {
    if depth >= labels.len() {
        // Branching past all structured blocks returns from the current function.
        return Ok(None);
    }
    let target_idx = labels.len() - 1 - depth;
    let target = labels[target_idx];
    let keep = match target.kind {
        LabelKind::Loop => 0,
        LabelKind::Block => target.arity,
    };
    let mut saved = Vec::with_capacity(keep);
    for _ in 0..keep {
        saved.push(pop_val(stack)?);
    }
    saved.reverse();
    stack.truncate(target.stack_height);
    stack.extend(saved);

    match target.kind {
        LabelKind::Loop => {
            labels.truncate(target_idx + 1);
            Ok(Some(target.start_pc + 1))
        }
        LabelKind::Block => {
            labels.truncate(target_idx);
            Ok(Some(target.end_pc + 1))
        }
    }
}

fn bin_i32(stack: &mut Vec<WasmVal>, op: fn(i32, i32) -> i32) -> Result<(), RuntimeError> {
    let b = pop_val(stack)?.as_i32()?;
    let a = pop_val(stack)?.as_i32()?;
    stack.push(WasmVal::I32(op(a, b)));
    Ok(())
}

fn bin_i32_cmp(stack: &mut Vec<WasmVal>, op: fn(i32, i32) -> bool) -> Result<(), RuntimeError> {
    let b = pop_val(stack)?.as_i32()?;
    let a = pop_val(stack)?.as_i32()?;
    stack.push(WasmVal::I32(i32::from(op(a, b))));
    Ok(())
}

fn bin_i64(stack: &mut Vec<WasmVal>, op: fn(i64, i64) -> i64) -> Result<(), RuntimeError> {
    let b = pop_val(stack)?.as_i64()?;
    let a = pop_val(stack)?.as_i64()?;
    stack.push(WasmVal::I64(op(a, b)));
    Ok(())
}

fn wasm_i64_shift(amount: i64) -> u32 {
    u32::from(amount.to_le_bytes()[0] & 63)
}

fn wasm_len_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn wasm_len_i32(len: usize) -> i32 {
    i32::try_from(len).unwrap_or(i32::MAX)
}

fn bin_i64_cmp(stack: &mut Vec<WasmVal>, op: fn(i64, i64) -> bool) -> Result<(), RuntimeError> {
    let b = pop_val(stack)?.as_i64()?;
    let a = pop_val(stack)?.as_i64()?;
    stack.push(WasmVal::I32(i32::from(op(a, b))));
    Ok(())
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
                body.push(0x0B); // end
                encode_u32(wasm_len_u32(body.len()), &mut sec);
                sec.extend_from_slice(&body);
            }
            push_section(&mut out, 10, &sec);
        }

        if !self.data_segments.is_empty() {
            let mut sec = Vec::new();
            encode_u32(wasm_len_u32(self.data_segments.len()), &mut sec);
            for (offset, bytes) in &self.data_segments {
                sec.push(0x00); // active memory 0
                sec.push(0x41); // i32.const
                encode_i32(offset.cast_signed(), &mut sec);
                sec.push(0x0B); // end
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

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginCapabilities;

    #[test]
    fn wasm_vm_executes_arithmetic_loops_and_pawsh_host_imports() {
        let mut b = WasmBinaryBuilder::new();
        let ty_ptr_len_to_i32 = b.add_type(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
        let ty_log = b.add_type(
            vec![ValType::I32, ValType::I32, ValType::I32],
            vec![ValType::I32],
        );
        let ty_void_to_i32 = b.add_type(vec![], vec![ValType::I32]);
        let ty_i32_to_i32 = b.add_type(vec![ValType::I32], vec![ValType::I32]);

        let imp_log = b.add_func_import("pawsh", "log", ty_log);
        let imp_reg_cmd = b.add_func_import("pawsh", "register_command", ty_ptr_len_to_i32);
        let imp_set_seg = b.add_func_import("pawsh", "set_status_segment", ty_ptr_len_to_i32);
        let imp_write_res = b.add_func_import("pawsh", "write_result_json", ty_ptr_len_to_i32);

        b.set_memory(1, Some(4));
        b.export_memory("memory");

        let (log_ptr, log_len) = b.add_data(64, b"wasm plugin activated");
        let (cmd_ptr, cmd_len) = b.add_data(
            128,
            br#"{"id":"ext.wasm.hello","title":"WASM Hello","handler":"run_hello"}"#,
        );
        let (seg_ptr, seg_len) = b.add_data(
            256,
            br#"{"id":"wasm_badge","text":"WASM OK","align":"right","tone":"success"}"#,
        );
        let (res_ptr, res_len) = b.add_data(384, br#"{"greeting":"hello from wasm"}"#);

        // activate() -> i32
        let mut act_code = Vec::new();
        // pawsh.log(2, log_ptr, log_len)
        act_code.push(0x41);
        encode_i32(2, &mut act_code);
        act_code.push(0x41);
        encode_i32(log_ptr, &mut act_code);
        act_code.push(0x41);
        encode_i32(log_len, &mut act_code);
        act_code.push(0x10);
        encode_u32(imp_log, &mut act_code);
        act_code.push(0x1A); // drop
        // pawsh.register_command(cmd_ptr, cmd_len)
        act_code.push(0x41);
        encode_i32(cmd_ptr, &mut act_code);
        act_code.push(0x41);
        encode_i32(cmd_len, &mut act_code);
        act_code.push(0x10);
        encode_u32(imp_reg_cmd, &mut act_code);
        act_code.push(0x1A);
        // pawsh.set_status_segment(seg_ptr, seg_len)
        act_code.push(0x41);
        encode_i32(seg_ptr, &mut act_code);
        act_code.push(0x41);
        encode_i32(seg_len, &mut act_code);
        act_code.push(0x10);
        encode_u32(imp_set_seg, &mut act_code);

        let fn_activate = b.add_function(ty_void_to_i32, vec![], act_code);
        b.export_func("activate", fn_activate);

        // run_hello() -> i32
        let mut hello_code = Vec::new();
        hello_code.push(0x41);
        encode_i32(res_ptr, &mut hello_code);
        hello_code.push(0x41);
        encode_i32(res_len, &mut hello_code);
        hello_code.push(0x10);
        encode_u32(imp_write_res, &mut hello_code);
        let fn_hello = b.add_function(ty_void_to_i32, vec![], hello_code);
        b.export_func("run_hello", fn_hello);

        // sum_to(n: i32) -> i32 using loop + br_if
        let mut sum_code = Vec::new();
        // local 0 = n, local 1 = acc, local 2 = i
        // loop: acc += i; i += 1; br_if 0 (i <= n)
        sum_code.extend_from_slice(&[
            0x03, 0x40, // loop void
            0x20, 0x01, 0x20, 0x02, 0x6A, 0x21, 0x01, // acc = acc + i
            0x20, 0x02, 0x41, 0x01, 0x6A, 0x22, 0x02, // i = i + 1 (tee)
            0x20, 0x00, 0x4C, // i <= n (i32.le_s)
            0x0D, 0x00, // br_if 0
            0x0B, // end loop
            0x20, 0x01, // return acc
        ]);
        let fn_sum = b.add_function(ty_i32_to_i32, vec![(2, ValType::I32)], sum_code);
        b.export_func("sum_to", fn_sum);

        let wasm_bytes = b.finish();
        let module = WasmModule::decode(&wasm_bytes).unwrap();
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.wasm"),
            PluginCapabilities::COMMANDS | PluginCapabilities::STATUS_BAR_UI,
        );
        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.wasm"),
            module,
            SandboxLimits::default(),
            &mut bridge,
        )
        .unwrap();

        let res = inst.call_export("activate", &[], &mut bridge).unwrap();
        assert_eq!(res, vec![WasmVal::I32(0)]);
        assert_eq!(bridge.contributions().commands.len(), 1);
        assert_eq!(bridge.contributions().commands[0].id, "ext.wasm.hello");
        assert_eq!(bridge.contributions().status_segments.len(), 1);
        assert_eq!(bridge.contributions().status_segments[0].text, "WASM OK");
        assert_eq!(bridge.contributions().logs.len(), 1);

        let sum = inst
            .call_export("sum_to", &[WasmVal::I32(10)], &mut bridge)
            .unwrap();
        assert_eq!(sum, vec![WasmVal::I32(55)]);

        let _ = inst.call_export("run_hello", &[], &mut bridge).unwrap();
        assert_eq!(
            bridge.take_result_json().as_deref(),
            Some(r#"{"greeting":"hello from wasm"}"#)
        );
    }

    #[test]
    fn wasm_vm_stops_infinite_loop_via_fuel_metering() {
        let mut b = WasmBinaryBuilder::new();
        let ty = b.add_type(vec![], vec![]);
        // loop { br 0 }
        let code = vec![0x03, 0x40, 0x0C, 0x00, 0x0B];
        let f = b.add_function(ty, vec![], code);
        b.export_func("spin", f);

        let module = WasmModule::decode(&b.finish()).unwrap();
        let mut bridge =
            PluginHostBridge::new(PluginId::from("com.test.spin"), PluginCapabilities::empty());
        let limits = SandboxLimits {
            max_fuel: 1_500,
            ..SandboxLimits::default()
        };
        let mut inst =
            WasmInstance::instantiate(PluginId::from("com.test.spin"), module, limits, &mut bridge)
                .unwrap();

        let err = inst.call_export("spin", &[], &mut bridge).unwrap_err();
        assert!(matches!(err, RuntimeError::FuelExhausted { .. }));
    }

    #[test]
    fn wasm_vm_enforces_memory_bounds_grow_cap_call_depth_and_capability_denial() {
        let mut b = WasmBinaryBuilder::new();
        let ty_ptr_len = b.add_type(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
        let ty_i32_to_i32 = b.add_type(vec![ValType::I32], vec![ValType::I32]);
        let ty_void_to_i32 = b.add_type(vec![], vec![ValType::I32]);

        let imp_seg = b.add_func_import("pawsh", "set_status_segment", ty_ptr_len);
        b.set_memory(1, Some(4));
        let (seg_ptr, seg_len) = b.add_data(16, br#"{"id":"x","text":"denied"}"#);

        // 1. Call set_status_segment without STATUS_BAR_UI capability
        let mut denied_code = Vec::new();
        denied_code.push(0x41);
        encode_i32(seg_ptr, &mut denied_code);
        denied_code.push(0x41);
        encode_i32(seg_len, &mut denied_code);
        denied_code.push(0x10);
        encode_u32(imp_seg, &mut denied_code);
        let fn_denied = b.add_function(ty_void_to_i32, vec![], denied_code);
        b.export_func("try_status", fn_denied);

        // 2. Store/load in bounds + out-of-bounds read at offset 200_000
        let mut oob_code = Vec::new();
        oob_code.push(0x41);
        encode_i32(200_000, &mut oob_code);
        oob_code.extend_from_slice(&[0x28, 0x02, 0x00]); // i32.load align=2 offset=0
        let fn_oob = b.add_function(ty_void_to_i32, vec![], oob_code);
        b.export_func("read_oob", fn_oob);

        // 3. memory.grow(10) exceeds sandbox cap -> returns -1 cleanly
        let grow_code = vec![0x41, 10, 0x40, 0x00]; // i32.const 10; memory.grow 0
        let fn_grow = b.add_function(ty_void_to_i32, vec![], grow_code);
        b.export_func("try_grow", fn_grow);

        // 4. Infinite recursion -> CallDepthExceeded
        let recurse_idx = (1 + 3) as u32; // 1 import + 3 prior local funcs
        let mut rec_code = vec![0x20, 0x00, 0x10];
        encode_u32(recurse_idx, &mut rec_code);
        let fn_rec = b.add_function(ty_i32_to_i32, vec![], rec_code);
        assert_eq!(fn_rec, recurse_idx);
        b.export_func("recurse", fn_rec);

        // 5. If/else branching
        let mut branch_code = Vec::new();
        branch_code.extend_from_slice(&[
            0x20, 0x00, // local.get 0
            0x04, 0x7F, // if (result i32)
            0x41, 11,   // i32.const 11
            0x05, // else
            0x41, 22,   // i32.const 22
            0x0B, // end
        ]);
        let fn_branch = b.add_function(ty_i32_to_i32, vec![], branch_code);
        b.export_func("branch", fn_branch);

        let module = WasmModule::decode(&b.finish()).unwrap();
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.bounds"),
            PluginCapabilities::COMMANDS, // NOTE: no STATUS_BAR_UI
        );
        let limits = SandboxLimits {
            max_memory_pages: 2,
            max_call_depth: 12,
            ..SandboxLimits::default()
        };
        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.bounds"),
            module,
            limits,
            &mut bridge,
        )
        .unwrap();

        assert!(matches!(
            inst.call_export("try_status", &[], &mut bridge),
            Err(RuntimeError::CapabilityDenied {
                capability: "STATUS_BAR_UI",
                ..
            })
        ));
        assert!(matches!(
            inst.call_export("read_oob", &[], &mut bridge),
            Err(RuntimeError::MemoryOutOfBounds { .. })
        ));
        assert_eq!(
            inst.call_export("try_grow", &[], &mut bridge).unwrap(),
            vec![WasmVal::I32(-1)]
        );
        assert!(matches!(
            inst.call_export("recurse", &[WasmVal::I32(1)], &mut bridge),
            Err(RuntimeError::CallDepthExceeded { .. })
        ));
        assert_eq!(
            inst.call_export("branch", &[WasmVal::I32(1)], &mut bridge)
                .unwrap(),
            vec![WasmVal::I32(11)]
        );
        assert_eq!(
            inst.call_export("branch", &[WasmVal::I32(0)], &mut bridge)
                .unwrap(),
            vec![WasmVal::I32(22)]
        );
    }

    #[test]
    fn wasm_vm_supports_i18n_register_locale_and_t_host_imports() {
        let mut b = WasmBinaryBuilder::new();
        let ty_ptr_len = b.add_type(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
        let ty_t = b.add_type(
            vec![ValType::I32, ValType::I32, ValType::I32, ValType::I32],
            vec![ValType::I32],
        );
        let ty_void_i32 = b.add_type(vec![], vec![ValType::I32]);

        let imp_reg = b.add_func_import("pawsh", "i18n_register", ty_ptr_len);
        let imp_locale = b.add_func_import("pawsh", "i18n_locale", ty_ptr_len);
        let imp_t = b.add_func_import("pawsh", "i18n_t", ty_t);
        b.set_memory(1, Some(2));
        b.export_memory("memory");

        let (en_p, en_l) = b.add_data(
            64,
            br#"{"locale":"en","namespace":"wasm_mod","entries":{"hello":"Hello WASM"}}"#,
        );
        let (zh_p, zh_l) = b.add_data(
            256,
            r#"{"locale":"zh-CN","namespace":"wasm_mod","entries":{"hello":"你好 WASM"}}"#
                .as_bytes(),
        );
        let (key_p, key_l) = b.add_data(512, b"wasm_mod.hello");

        // activate(): registers EN + zh-CN bundles
        let mut act = Vec::new();
        for (p, l) in [(en_p, en_l), (zh_p, zh_l)] {
            act.push(0x41);
            encode_i32(p, &mut act);
            act.push(0x41);
            encode_i32(l, &mut act);
            act.push(0x10);
            encode_u32(imp_reg, &mut act);
            act.push(0x1A);
        }
        act.push(0x41);
        encode_i32(0, &mut act);
        let fn_act = b.add_function(ty_void_i32, vec![], act);
        b.export_func("activate", fn_act);

        // read_locale() -> writes into mem[1024..], returns len
        let mut loc_code = Vec::new();
        loc_code.push(0x41);
        encode_i32(1024, &mut loc_code);
        loc_code.push(0x41);
        encode_i32(32, &mut loc_code);
        loc_code.push(0x10);
        encode_u32(imp_locale, &mut loc_code);
        let fn_loc = b.add_function(ty_void_i32, vec![], loc_code);
        b.export_func("read_locale", fn_loc);

        // read_hello() -> writes translated string into mem[1280..], returns len
        let mut t_code = Vec::new();
        t_code.push(0x41);
        encode_i32(key_p, &mut t_code);
        t_code.push(0x41);
        encode_i32(key_l, &mut t_code);
        t_code.push(0x41);
        encode_i32(1280, &mut t_code);
        t_code.push(0x41);
        encode_i32(128, &mut t_code);
        t_code.push(0x10);
        encode_u32(imp_t, &mut t_code);
        let fn_t = b.add_function(ty_void_i32, vec![], t_code);
        b.export_func("read_hello", fn_t);

        let module = WasmModule::decode(&b.finish()).unwrap();
        let mut bridge = PluginHostBridge::new(
            PluginId::from("com.test.i18n_wasm"),
            PluginCapabilities::empty(),
        );
        let mut inst = WasmInstance::instantiate(
            PluginId::from("com.test.i18n_wasm"),
            module,
            SandboxLimits::default(),
            &mut bridge,
        )
        .unwrap();

        inst.call_export("activate", &[], &mut bridge).unwrap();

        let loc_len = usize::try_from(
            inst.call_export("read_locale", &[], &mut bridge).unwrap()[0]
                .as_i32()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(&inst.memory()[1024..1024 + loc_len], b"en");

        let t_len = usize::try_from(
            inst.call_export("read_hello", &[], &mut bridge).unwrap()[0]
                .as_i32()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(&inst.memory()[1280..1280 + t_len], b"Hello WASM");

        bridge.i18n().set_locale(pawsh_core::Locale::ZhCn);
        let loc_len = usize::try_from(
            inst.call_export("read_locale", &[], &mut bridge).unwrap()[0]
                .as_i32()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(&inst.memory()[1024..1024 + loc_len], b"zh-CN");

        let t_len = usize::try_from(
            inst.call_export("read_hello", &[], &mut bridge).unwrap()[0]
                .as_i32()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(&inst.memory()[1280..1280 + t_len], "你好 WASM".as_bytes());
    }
}
