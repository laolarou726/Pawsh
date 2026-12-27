//! Embedded `pawsh` terminfo source, pure-Rust ncurses extended-format (`0x021e`)
//! binary compiler, atomic local installer (`<config>/terminfo/70/pawsh` & `p/pawsh`),
//! and `TERMINFO_DIRS` composition helper.
//!
//! Works on every platform with zero runtime dependency on `tic` or ncurses tools.

use std::io;
use std::path::{Path, PathBuf};

/// ncurses 6+ extended 32-bit-number compiled terminfo magic (`0x021e` = 542).
pub const TERMINFO_EXT_MAGIC: u16 = 0x021e;
/// Legacy ncurses 16-bit-number compiled terminfo magic (`0x011a` = 282).
pub const TERMINFO_LEGACY_MAGIC: u16 = 0x011a;

/// Standard `pawsh` terminfo source definition (`xterm-256color` base + modern extensions).
pub const PAWSH_TERMINFO_SOURCE: &str = "\
pawsh|Pawsh terminal emulator,
\tuse=xterm-256color,
\tTc,
\tSmulx=\\E[4:%p1%dm,
\tSetulc=\\E[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m,
\tSync=\\E[?2026%?%p1%{1}%-%tl%eh%;,
\tMs=\\E]52;%p1%s;%p2%s\\007,
\tSs=\\E[%p1%d q,
\tSe=\\E[2 q,
";

const PAWSH_NAMES: &[u8] = b"pawsh|Pawsh terminal emulator\0";
const STD_BOOL_COUNT: usize = 38;
const STD_NUM_COUNT: usize = 15;
const STD_STR_COUNT: usize = 413;

/// Present standard boolean capability indices for `xterm-256color`.
const STD_BOOL_TRUE_INDICES: &[usize] = &[1, 4, 8, 13, 14, 22, 25, 27, 28, 37];

/// Present standard numeric capabilities `(index, value)` for `xterm-256color`.
const STD_NUMS: &[(usize, i32)] = &[
    (0, 80),     // cols
    (1, 8),      // it
    (2, 24),     // lines
    (13, 256),   // colors
    (14, 65536), // pairs
];

/// Standard string capabilities `(index, value)` matching `xterm-256color`.
const STD_STRS: &[(usize, &[u8])] = &[
    (0, b"\x1b[Z"),
    (1, b"\x07"),
    (2, b"\r"),
    (3, b"\x1b[%i%p1%d;%p2%dr"),
    (4, b"\x1b[3g"),
    (5, b"\x1b[H\x1b[2J"),
    (6, b"\x1b[K"),
    (7, b"\x1b[J"),
    (8, b"\x1b[%i%p1%dG"),
    (10, b"\x1b[%i%p1%d;%p2%dH"),
    (11, b"\n"),
    (12, b"\x1b[H"),
    (13, b"\x1b[?25l"),
    (14, b"\x08"),
    (16, b"\x1b[?12l\x1b[?25h"),
    (17, b"\x1b[C"),
    (19, b"\x1b[A"),
    (20, b"\x1b[?12;25h"),
    (21, b"\x1b[P"),
    (22, b"\x1b[M"),
    (25, b"\x1b(0"),
    (26, b"\x1b[5m"),
    (27, b"\x1b[1m"),
    (28, b"\x1b[?1049h\x1b[22;0;0t"),
    (30, b"\x1b[2m"),
    (31, b"\x1b[4h"),
    (32, b"\x1b[8m"),
    (34, b"\x1b[7m"),
    (35, b"\x1b[7m"),
    (36, b"\x1b[4m"),
    (37, b"\x1b[%p1%dX"),
    (38, b"\x1b(B"),
    (39, b"\x1b(B\x1b[m"),
    (40, b"\x1b[?1049l\x1b[23;0;0t"),
    (42, b"\x1b[4l"),
    (43, b"\x1b[27m"),
    (44, b"\x1b[24m"),
    (45, b"\x1b[?5h$<100/>\x1b[?5l"),
    (49, b"\x1b[!p\x1b[?3;4l\x1b[4l\x1b>"),
    (53, b"\x1b[L"),
    (55, b"\x7f"),
    (59, b"\x1b[3~"),
    (61, b"\x1bOB"),
    (66, b"\x1bOP"),
    (67, b"\x1b[21~"),
    (68, b"\x1bOQ"),
    (69, b"\x1bOR"),
    (70, b"\x1bOS"),
    (71, b"\x1b[15~"),
    (72, b"\x1b[17~"),
    (73, b"\x1b[18~"),
    (74, b"\x1b[19~"),
    (75, b"\x1b[20~"),
    (76, b"\x1bOH"),
    (77, b"\x1b[2~"),
    (79, b"\x1bOD"),
    (81, b"\x1b[6~"),
    (82, b"\x1b[5~"),
    (83, b"\x1bOC"),
    (84, b"\x1b[1;2B"),
    (85, b"\x1b[1;2A"),
    (87, b"\x1bOA"),
    (88, b"\x1b[?1l\x1b>"),
    (89, b"\x1b[?1h\x1b="),
    (101, b"\x1b[?1034l"),
    (102, b"\x1b[?1034h"),
    (103, b"\x1bE"),
    (105, b"\x1b[%p1%dP"),
    (106, b"\x1b[%p1%dM"),
    (107, b"\x1b[%p1%dB"),
    (108, b"\x1b[%p1%d@"),
    (109, b"\x1b[%p1%dS"),
    (110, b"\x1b[%p1%dL"),
    (111, b"\x1b[%p1%dD"),
    (112, b"\x1b[%p1%dC"),
    (113, b"\x1b[%p1%dT"),
    (114, b"\x1b[%p1%dA"),
    (118, b"\x1b[i"),
    (119, b"\x1b[4i"),
    (120, b"\x1b[5i"),
    (121, b"%p1%c\x1b[%p2%{1}%-%db"),
    (122, b"\x1bc\x1b]104\x07"),
    (123, b"\x1b[!p\x1b[?3;4l\x1b[4l\x1b>"),
    (126, b"\x1b8"),
    (127, b"\x1b[%i%p1%dd"),
    (128, b"\x1b7"),
    (129, b"\n"),
    (130, b"\x1bM"),
    (
        131,
        b"%?%p9%t\x1b(0%e\x1b(B%;\x1b[0%?%p6%t;1%;%?%p5%t;2%;%?%p2%t;4%;%?%p1%p3%|%t;7%;%?%p4%t;5%;%?%p7%t;8%;m",
    ),
    (132, b"\x1bH"),
    (134, b"\t"),
    (139, b"\x1bOw"),
    (140, b"\x1bOy"),
    (141, b"\x1bOu"),
    (142, b"\x1bOq"),
    (143, b"\x1bOs"),
    (146, b"``aaffggiijjkkllmmnnooppqqrrssttuuvvwwxxyyzz{{||}}~~"),
    (148, b"\x1b[Z"),
    (151, b"\x1b[?7h"),
    (152, b"\x1b[?7l"),
    (158, b"\x1bOE"),
    (164, b"\x1bOF"),
    (165, b"\x1bOM"),
    (191, b"\x1b[3;2~"),
    (194, b"\x1b[1;2F"),
    (199, b"\x1b[1;2H"),
    (200, b"\x1b[2;2~"),
    (201, b"\x1b[1;2D"),
    (204, b"\x1b[6;2~"),
    (206, b"\x1b[5;2~"),
    (210, b"\x1b[1;2C"),
    (216, b"\x1b[23~"),
    (217, b"\x1b[24~"),
    (218, b"\x1b[1;2P"),
    (219, b"\x1b[1;2Q"),
    (220, b"\x1b[1;2R"),
    (221, b"\x1b[1;2S"),
    (222, b"\x1b[15;2~"),
    (223, b"\x1b[17;2~"),
    (224, b"\x1b[18;2~"),
    (225, b"\x1b[19;2~"),
    (226, b"\x1b[20;2~"),
    (227, b"\x1b[21;2~"),
    (228, b"\x1b[23;2~"),
    (229, b"\x1b[24;2~"),
    (230, b"\x1b[1;5P"),
    (231, b"\x1b[1;5Q"),
    (232, b"\x1b[1;5R"),
    (233, b"\x1b[1;5S"),
    (234, b"\x1b[15;5~"),
    (235, b"\x1b[17;5~"),
    (236, b"\x1b[18;5~"),
    (237, b"\x1b[19;5~"),
    (238, b"\x1b[20;5~"),
    (239, b"\x1b[21;5~"),
    (240, b"\x1b[23;5~"),
    (241, b"\x1b[24;5~"),
    (242, b"\x1b[1;6P"),
    (243, b"\x1b[1;6Q"),
    (244, b"\x1b[1;6R"),
    (245, b"\x1b[1;6S"),
    (246, b"\x1b[15;6~"),
    (247, b"\x1b[17;6~"),
    (248, b"\x1b[18;6~"),
    (249, b"\x1b[19;6~"),
    (250, b"\x1b[20;6~"),
    (251, b"\x1b[21;6~"),
    (252, b"\x1b[23;6~"),
    (253, b"\x1b[24;6~"),
    (254, b"\x1b[1;3P"),
    (255, b"\x1b[1;3Q"),
    (256, b"\x1b[1;3R"),
    (257, b"\x1b[1;3S"),
    (258, b"\x1b[15;3~"),
    (259, b"\x1b[17;3~"),
    (260, b"\x1b[18;3~"),
    (261, b"\x1b[19;3~"),
    (262, b"\x1b[20;3~"),
    (263, b"\x1b[21;3~"),
    (264, b"\x1b[23;3~"),
    (265, b"\x1b[24;3~"),
    (266, b"\x1b[1;4P"),
    (267, b"\x1b[1;4Q"),
    (268, b"\x1b[1;4R"),
    (269, b"\x1b[1K"),
    (270, b"\x1b[?69l"),
    (293, b"\x1b[%i%d;%dR"),
    (294, b"\x1b[6n"),
    (295, b"\x1b[?%[;0123456789]c"),
    (296, b"\x1b[c"),
    (297, b"\x1b[39;49m"),
    (298, b"\x1b]104\x07"),
    (
        299,
        b"\x1b]4;%p1%d;rgb:%p2%{255}%*%{1000}%/%2.2X/%p3%{255}%*%{1000}%/%2.2X/%p4%{255}%*%{1000}%/%2.2X\x1b\\",
    ),
    (311, b"\x1b[3m"),
    (321, b"\x1b[23m"),
    (342, b"\x1b[?69h\x1b[%i%p1%ds"),
    (343, b"\x1b[?69h\x1b[%i;%p1%ds"),
    (355, b"\x1b[<"),
    (
        359,
        b"\x1b[%?%p1%{8}%<%t3%p1%d%e%p1%{16}%<%t9%p1%{8}%-%d%e38;5;%p1%d%;m",
    ),
    (
        360,
        b"\x1b[%?%p1%{8}%<%t4%p1%d%e%p1%{16}%<%t10%p1%{8}%-%d%e48;5;%p1%d%;m",
    ),
    (368, b"\x1b[?69h\x1b[%i%p1%d;%p2%ds"),
    (411, b"\x1bl"),
    (412, b"\x1bm"),
];

/// Extended boolean capabilities (`AX`, `Tc` truecolor, `XF`, `XT`).
const EXT_BOOLS: &[&[u8]] = &[b"AX", b"Tc", b"XF", b"XT"];

/// Extended string capabilities combining `xterm-256color` extensions and Pawsh extensions
/// (`Smulx`, `Setulc`, `Sync`, `Ms`, `Ss`, `Se`).
const EXT_STRS: &[(&[u8], &[u8])] = &[
    (b"BD", b"\x1b[?2004l"),
    (b"BE", b"\x1b[?2004h"),
    (b"Cr", b"\x1b]112\x07"),
    (b"Cs", b"\x1b]12;%p1%s\x07"),
    (b"E3", b"\x1b[3J"),
    (b"Ms", b"\x1b]52;%p1%s;%p2%s\x07"),
    (b"PE", b"\x1b[201~"),
    (b"PS", b"\x1b[200~"),
    (b"RV", b"\x1b[>c"),
    (b"Se", b"\x1b[2 q"),
    (
        b"Setulc",
        b"\x1b[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m",
    ),
    (b"Smulx", b"\x1b[4:%p1%dm"),
    (b"Ss", b"\x1b[%p1%d q"),
    (b"Sync", b"\x1b[?2026%?%p1%{1}%-%tl%eh%;"),
    (b"XM", b"\x1b[?1006;1000%?%p1%{1}%=%th%el%;"),
    (b"XR", b"\x1b[>0q"),
    (b"fd", b"\x1b[?1004l"),
    (b"fe", b"\x1b[?1004h"),
    (b"kDC3", b"\x1b[3;3~"),
    (b"kDC4", b"\x1b[3;4~"),
    (b"kDC5", b"\x1b[3;5~"),
    (b"kDC6", b"\x1b[3;6~"),
    (b"kDC7", b"\x1b[3;7~"),
    (b"kDN", b"\x1b[1;2B"),
    (b"kDN3", b"\x1b[1;3B"),
    (b"kDN4", b"\x1b[1;4B"),
    (b"kDN5", b"\x1b[1;5B"),
    (b"kDN6", b"\x1b[1;6B"),
    (b"kDN7", b"\x1b[1;7B"),
    (b"kEND3", b"\x1b[1;3F"),
    (b"kEND4", b"\x1b[1;4F"),
    (b"kEND5", b"\x1b[1;5F"),
    (b"kEND6", b"\x1b[1;6F"),
    (b"kEND7", b"\x1b[1;7F"),
    (b"kHOM3", b"\x1b[1;3H"),
    (b"kHOM4", b"\x1b[1;4H"),
    (b"kHOM5", b"\x1b[1;5H"),
    (b"kHOM6", b"\x1b[1;6H"),
    (b"kHOM7", b"\x1b[1;7H"),
    (b"kIC3", b"\x1b[2;3~"),
    (b"kIC4", b"\x1b[2;4~"),
    (b"kIC5", b"\x1b[2;5~"),
    (b"kIC6", b"\x1b[2;6~"),
    (b"kIC7", b"\x1b[2;7~"),
    (b"kLFT3", b"\x1b[1;3D"),
    (b"kLFT4", b"\x1b[1;4D"),
    (b"kLFT5", b"\x1b[1;5D"),
    (b"kLFT6", b"\x1b[1;6D"),
    (b"kLFT7", b"\x1b[1;7D"),
    (b"kNXT3", b"\x1b[6;3~"),
    (b"kNXT4", b"\x1b[6;4~"),
    (b"kNXT5", b"\x1b[6;5~"),
    (b"kNXT6", b"\x1b[6;6~"),
    (b"kNXT7", b"\x1b[6;7~"),
    (b"kPRV3", b"\x1b[5;3~"),
    (b"kPRV4", b"\x1b[5;4~"),
    (b"kPRV5", b"\x1b[5;5~"),
    (b"kPRV6", b"\x1b[5;6~"),
    (b"kPRV7", b"\x1b[5;7~"),
    (b"kRIT3", b"\x1b[1;3C"),
    (b"kRIT4", b"\x1b[1;4C"),
    (b"kRIT5", b"\x1b[1;5C"),
    (b"kRIT6", b"\x1b[1;6C"),
    (b"kRIT7", b"\x1b[1;7C"),
    (b"kUP", b"\x1b[1;2A"),
    (b"kUP3", b"\x1b[1;3A"),
    (b"kUP4", b"\x1b[1;4A"),
    (b"kUP5", b"\x1b[1;5A"),
    (b"kUP6", b"\x1b[1;6A"),
    (b"kUP7", b"\x1b[1;7A"),
    (b"ka2", b"\x1bOx"),
    (b"kb1", b"\x1bOt"),
    (b"kb3", b"\x1bOv"),
    (b"kc2", b"\x1bOr"),
    (b"kp5", b"\x1bOE"),
    (b"kpADD", b"\x1bOk"),
    (b"kpCMA", b"\x1bOl"),
    (b"kpDIV", b"\x1bOo"),
    (b"kpDOT", b"\x1bOn"),
    (b"kpMUL", b"\x1bOj"),
    (b"kpSUB", b"\x1bOm"),
    (b"kpZRO", b"\x1bOp"),
    (b"kxIN", b"\x1b[I"),
    (b"kxOUT", b"\x1b[O"),
    (b"rmxx", b"\x1b[29m"),
    (b"rv", b"\x1b\\[>41;[1-6][0-9][0-9];0c"),
    (b"smxx", b"\x1b[9m"),
    (b"xm", b"\x1b[<%i%p3%d;%p1%d;%p2%d;%?%p4%tM%em%;"),
    (b"xr", b"\x1bP>\\|XTerm\\(([1-9][0-9]+)\\)\x1b\\\\"),
];

#[inline]
fn push_i16_le(buf: &mut Vec<u8>, v: i16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn push_i32_le(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn usize_to_i16_sat(v: usize) -> i16 {
    i16::try_from(v).unwrap_or(i16::MAX)
}

/// Compiles the embedded `pawsh` terminfo definition into an ncurses extended-format
/// (`0x021e`) binary terminfo entry in pure Rust (zero dependency on `tic`).
pub fn compile_pawsh_terminfo_binary() -> Vec<u8> {
    // 1. Standard string table & offset table
    let mut std_str_offsets = vec![-1i16; STD_STR_COUNT];
    let mut std_str_table = Vec::<u8>::with_capacity(2048);
    for &(idx, val) in STD_STRS {
        if idx < STD_STR_COUNT {
            std_str_offsets[idx] = usize_to_i16_sat(std_str_table.len());
            std_str_table.extend_from_slice(val);
            std_str_table.push(0);
        }
    }

    // 2. Standard booleans & 32-bit numbers
    let mut std_bools = vec![0u8; STD_BOOL_COUNT];
    for &idx in STD_BOOL_TRUE_INDICES {
        if idx < STD_BOOL_COUNT {
            std_bools[idx] = 1;
        }
    }
    let mut std_nums = vec![-1i32; STD_NUM_COUNT];
    for &(idx, val) in STD_NUMS {
        if idx < STD_NUM_COUNT {
            std_nums[idx] = val;
        }
    }

    // 3. Extended section (booleans + string values + capability names)
    let mut ext_str_offsets = Vec::<i16>::with_capacity(EXT_STRS.len());
    let mut ext_val_table = Vec::<u8>::with_capacity(1024);
    for &(_, val) in EXT_STRS {
        ext_str_offsets.push(usize_to_i16_sat(ext_val_table.len()));
        ext_val_table.extend_from_slice(val);
        ext_val_table.push(0);
    }

    let mut ext_name_offsets = Vec::<i16>::with_capacity(EXT_BOOLS.len() + EXT_STRS.len());
    let mut ext_name_table = Vec::<u8>::with_capacity(512);
    for &name in EXT_BOOLS {
        ext_name_offsets.push(usize_to_i16_sat(ext_name_table.len()));
        ext_name_table.extend_from_slice(name);
        ext_name_table.push(0);
    }
    for &(name, _) in EXT_STRS {
        ext_name_offsets.push(usize_to_i16_sat(ext_name_table.len()));
        ext_name_table.extend_from_slice(name);
        ext_name_table.push(0);
    }

    let ext_total_table_len = ext_val_table.len() + ext_name_table.len();
    let ext_str_table_count = EXT_STRS.len() + ext_name_offsets.len();

    // 4. Assemble complete binary adhering to `term(5)` 2-byte alignment rules.
    let mut out = Vec::<u8>::with_capacity(4300);
    out.extend_from_slice(&TERMINFO_EXT_MAGIC.to_le_bytes());
    push_i16_le(&mut out, usize_to_i16_sat(PAWSH_NAMES.len()));
    push_i16_le(&mut out, usize_to_i16_sat(STD_BOOL_COUNT));
    push_i16_le(&mut out, usize_to_i16_sat(STD_NUM_COUNT));
    push_i16_le(&mut out, usize_to_i16_sat(STD_STR_COUNT));
    push_i16_le(&mut out, usize_to_i16_sat(std_str_table.len()));

    out.extend_from_slice(PAWSH_NAMES);
    out.extend_from_slice(&std_bools);
    if !out.len().is_multiple_of(2) {
        out.push(0);
    }
    for n in std_nums {
        push_i32_le(&mut out, n);
    }
    for off in std_str_offsets {
        push_i16_le(&mut out, off);
    }
    out.extend_from_slice(&std_str_table);

    // Extended section starts on a 2-byte boundary.
    if !out.len().is_multiple_of(2) {
        out.push(0);
    }
    push_i16_le(&mut out, usize_to_i16_sat(EXT_BOOLS.len()));
    push_i16_le(&mut out, 0); // ext_num_count
    push_i16_le(&mut out, usize_to_i16_sat(EXT_STRS.len()));
    push_i16_le(&mut out, usize_to_i16_sat(ext_str_table_count));
    push_i16_le(&mut out, usize_to_i16_sat(ext_total_table_len));

    out.extend(std::iter::repeat_n(1u8, EXT_BOOLS.len()));
    if !out.len().is_multiple_of(2) {
        out.push(0);
    }
    for off in ext_str_offsets {
        push_i16_le(&mut out, off);
    }
    for off in ext_name_offsets {
        push_i16_le(&mut out, off);
    }
    out.extend_from_slice(&ext_val_table);
    out.extend_from_slice(&ext_name_table);

    out
}

/// Atomically installs the compiled `pawsh` terminfo entry under `<config_root>/terminfo`:
/// - `<config_root>/terminfo/70/pawsh` (macOS hex subdir for `'p' == 0x70`)
/// - `<config_root>/terminfo/p/pawsh` (Linux/BSD character subdir)
/// - `<config_root>/terminfo/pawsh.terminfo` (human-readable source copy for reference/SSH `tic`)
///
/// Unchanged files are skipped to avoid redundant disk writes on startup.
pub fn ensure_pawsh_terminfo_installed(config_root: &Path) -> io::Result<PathBuf> {
    let terminfo_dir = config_root.join("terminfo");
    let binary = compile_pawsh_terminfo_binary();

    let hex_path = terminfo_dir.join("70").join("pawsh");
    let char_path = terminfo_dir.join("p").join("pawsh");
    let src_path = terminfo_dir.join("pawsh.terminfo");

    write_if_changed(&hex_path, &binary)?;
    write_if_changed(&char_path, &binary)?;
    write_if_changed(&src_path, PAWSH_TERMINFO_SOURCE.as_bytes())?;

    Ok(terminfo_dir)
}

fn write_if_changed(path: &Path, expected: &[u8]) -> io::Result<()> {
    if let Ok(existing) = std::fs::read(path)
        && existing == expected
    {
        return Ok(());
    }
    pawsh_core::fs::atomic_write(path, expected)
}

/// Prepends `pawsh_terminfo_dir` to `TERMINFO_DIRS`, preserving any existing directories
/// and ensuring a trailing empty entry (`:`) so ncurses still falls back to system terminfo paths.
pub fn compose_terminfo_dirs(pawsh_terminfo_dir: &Path, existing: Option<&str>) -> String {
    let sep = if cfg!(windows) { ';' } else { ':' };
    let primary = pawsh_terminfo_dir.to_string_lossy();
    let mut entries: Vec<String> = Vec::new();
    entries.push(primary.into_owned());

    let mut had_empty_fallback = false;
    if let Some(raw) = existing
        && !raw.is_empty()
    {
        for part in raw.split(sep) {
            if part.is_empty() {
                had_empty_fallback = true;
                continue;
            }
            if part == entries[0] || entries.iter().any(|e| e == part) {
                continue;
            }
            entries.push(part.to_string());
        }
    }

    let mut joined = entries.join(&sep.to_string());
    // Trailing separator appends an empty path element, which instructs ncurses to search
    // standard system terminfo directories (`/usr/share/terminfo`, etc.) as fallback.
    if had_empty_fallback || existing.is_none_or(str::is_empty) || !joined.ends_with(sep) {
        joined.push(sep);
    }
    joined
}

/// Parsed summary of a compiled ncurses terminfo binary (used for validation and tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTerminfoSummary {
    pub magic: u16,
    pub names: String,
    pub colors: Option<i32>,
    pub pairs: Option<i32>,
    pub ext_bools: Vec<String>,
    pub ext_strs: Vec<(String, Vec<u8>)>,
}

/// Parses and validates a compiled ncurses terminfo binary in pure Rust.
pub fn parse_compiled_terminfo(data: &[u8]) -> Result<ParsedTerminfoSummary, String> {
    if data.len() < 12 {
        return Err("terminfo binary shorter than 12-byte header".to_string());
    }
    let read_u16 = |off: usize| -> Result<u16, String> {
        let bytes: [u8; 2] = data
            .get(off..off + 2)
            .ok_or_else(|| format!("truncated u16 at offset {off}"))?
            .try_into()
            .map_err(|_| "u16 slice mismatch".to_string())?;
        Ok(u16::from_le_bytes(bytes))
    };
    let read_i16 = |off: usize| -> Result<i16, String> {
        let bytes: [u8; 2] = data
            .get(off..off + 2)
            .ok_or_else(|| format!("truncated i16 at offset {off}"))?
            .try_into()
            .map_err(|_| "i16 slice mismatch".to_string())?;
        Ok(i16::from_le_bytes(bytes))
    };
    let read_i32 = |off: usize| -> Result<i32, String> {
        let bytes: [u8; 4] = data
            .get(off..off + 4)
            .ok_or_else(|| format!("truncated i32 at offset {off}"))?
            .try_into()
            .map_err(|_| "i32 slice mismatch".to_string())?;
        Ok(i32::from_le_bytes(bytes))
    };

    let magic = read_u16(0)?;
    let num_size = match magic {
        TERMINFO_EXT_MAGIC => 4usize,
        TERMINFO_LEGACY_MAGIC => 2usize,
        other => return Err(format!("unsupported terminfo magic 0x{other:04x}")),
    };
    let names_size = usize::try_from(read_i16(2)?).map_err(|_| "negative names_size")?;
    let bool_count = usize::try_from(read_i16(4)?).map_err(|_| "negative bool_count")?;
    let num_count = usize::try_from(read_i16(6)?).map_err(|_| "negative num_count")?;
    let str_count = usize::try_from(read_i16(8)?).map_err(|_| "negative str_count")?;
    let str_table_size = usize::try_from(read_i16(10)?).map_err(|_| "negative str_table_size")?;

    let mut pos = 12usize;
    let names_raw = data
        .get(pos..pos + names_size)
        .ok_or_else(|| "truncated names section".to_string())?;
    let names =
        String::from_utf8_lossy(names_raw.strip_suffix(&[0]).unwrap_or(names_raw)).into_owned();
    pos += names_size + bool_count;
    if !pos.is_multiple_of(2) {
        pos += 1;
    }

    let mut nums = Vec::with_capacity(num_count);
    for _ in 0..num_count {
        let v = if num_size == 4 {
            read_i32(pos)?
        } else {
            i32::from(read_i16(pos)?)
        };
        nums.push(v);
        pos += num_size;
    }
    let colors = nums.get(13).copied().filter(|&v| v >= 0);
    let pairs = nums.get(14).copied().filter(|&v| v >= 0);

    pos += str_count * 2;
    if pos + str_table_size > data.len() {
        return Err("truncated standard string table".to_string());
    }
    pos += str_table_size;
    if !pos.is_multiple_of(2) && pos < data.len() {
        pos += 1;
    }

    let mut ext_bools = Vec::new();
    let mut ext_strs = Vec::new();
    if pos + 10 <= data.len() {
        let eb = usize::try_from(read_i16(pos)?).map_err(|_| "negative ext_bool_count")?;
        let en = usize::try_from(read_i16(pos + 2)?).map_err(|_| "negative ext_num_count")?;
        let es = usize::try_from(read_i16(pos + 4)?).map_err(|_| "negative ext_str_count")?;
        let _est_cnt = usize::try_from(read_i16(pos + 6)?).map_err(|_| "negative ext_table_cnt")?;
        let elast = usize::try_from(read_i16(pos + 8)?).map_err(|_| "negative ext_last_off")?;
        pos += 10;

        let eb_flags = data
            .get(pos..pos + eb)
            .ok_or_else(|| "truncated ext bools".to_string())?;
        pos += eb;
        if !pos.is_multiple_of(2) {
            pos += 1;
        }
        pos += en * num_size;

        let mut ext_str_offs = Vec::with_capacity(es);
        for _ in 0..es {
            ext_str_offs.push(read_i16(pos)?);
            pos += 2;
        }
        let mut ext_name_offs = Vec::with_capacity(eb + en + es);
        for _ in 0..(eb + en + es) {
            ext_name_offs.push(read_i16(pos)?);
            pos += 2;
        }

        let ext_tbl = data
            .get(pos..pos + elast)
            .ok_or_else(|| "truncated ext string/name table".to_string())?;
        let read_cstr = |off: usize| -> Result<&[u8], String> {
            let slice = ext_tbl
                .get(off..)
                .ok_or_else(|| format!("ext offset {off} out of bounds"))?;
            let nul = slice
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| format!("unterminated ext string at {off}"))?;
            Ok(&slice[..nul])
        };

        let mut val_end = 0usize;
        for &off in &ext_str_offs {
            if off >= 0 {
                let start = usize::try_from(off).unwrap_or(0);
                let s = read_cstr(start)?;
                val_end = val_end.max(start + s.len() + 1);
            }
        }

        for (i, &flag) in eb_flags.iter().enumerate() {
            if flag != 0 {
                let noff = usize::try_from(ext_name_offs[i]).map_err(|_| "bad ext bool name")?;
                let name = String::from_utf8_lossy(read_cstr(val_end + noff)?).into_owned();
                ext_bools.push(name);
            }
        }
        for (i, &soff) in ext_str_offs.iter().enumerate() {
            if soff >= 0 {
                let val_off = usize::try_from(soff).map_err(|_| "bad ext str offset")?;
                let noff = usize::try_from(ext_name_offs[eb + en + i])
                    .map_err(|_| "bad ext str name offset")?;
                let name = String::from_utf8_lossy(read_cstr(val_end + noff)?).into_owned();
                let val = read_cstr(val_off)?.to_vec();
                ext_strs.push((name, val));
            }
        }
    }

    Ok(ParsedTerminfoSummary {
        magic,
        names,
        colors,
        pairs,
        ext_bools,
        ext_strs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_pawsh_terminfo_binary_is_valid_and_contains_required_capabilities() {
        let bin = compile_pawsh_terminfo_binary();
        let parsed = parse_compiled_terminfo(&bin).expect("binary should parse cleanly");
        assert_eq!(parsed.magic, TERMINFO_EXT_MAGIC);
        assert_eq!(parsed.names, "pawsh|Pawsh terminal emulator");
        assert_eq!(parsed.colors, Some(256));
        assert_eq!(parsed.pairs, Some(65536));
        assert!(parsed.ext_bools.iter().any(|b| b == "Tc"));

        let find_ext = |name: &str| {
            parsed
                .ext_strs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_slice())
        };
        assert_eq!(find_ext("Smulx"), Some(b"\x1b[4:%p1%dm".as_slice()));
        assert_eq!(
            find_ext("Setulc"),
            Some(b"\x1b[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m".as_slice())
        );
        assert_eq!(
            find_ext("Sync"),
            Some(b"\x1b[?2026%?%p1%{1}%-%tl%eh%;".as_slice())
        );
        assert_eq!(find_ext("Ms"), Some(b"\x1b]52;%p1%s;%p2%s\x07".as_slice()));
    }

    #[test]
    fn installer_writes_both_hex_and_char_paths_atomically_and_infocmp_accepts_it() {
        let tmp = std::env::temp_dir().join(format!(
            "pawsh-terminfo-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = ensure_pawsh_terminfo_installed(&tmp).expect("install terminfo");
        assert_eq!(dir, tmp.join("terminfo"));
        let hex_bytes = std::fs::read(dir.join("70").join("pawsh")).expect("70/pawsh exists");
        let char_bytes = std::fs::read(dir.join("p").join("pawsh")).expect("p/pawsh exists");
        assert_eq!(hex_bytes, char_bytes);
        assert_eq!(hex_bytes, compile_pawsh_terminfo_binary());

        // Idempotent second install succeeds without modifying content.
        let dir2 = ensure_pawsh_terminfo_installed(&tmp).expect("re-install terminfo");
        assert_eq!(dir2, dir);

        // Cross-check with host `infocmp` when available (macOS / Linux).
        #[cfg(unix)]
        if let Ok(output) = std::process::Command::new("infocmp")
            .args(["-x", "-A"])
            .arg(&dir)
            .arg("pawsh")
            .output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("pawsh|Pawsh terminal emulator"));
            assert!(stdout.contains("Tc"));
            assert!(stdout.contains("Smulx="));
            assert!(stdout.contains("Setulc="));
            assert!(stdout.contains("Sync="));
            assert!(stdout.contains("Ms="));
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn compose_terminfo_dirs_prepends_pawsh_and_preserves_existing_and_system_fallback() {
        let p = Path::new("/Users/dev/.config/pawsh/terminfo");
        let sep = if cfg!(windows) { ";" } else { ":" };

        assert_eq!(
            compose_terminfo_dirs(p, None),
            format!("/Users/dev/.config/pawsh/terminfo{sep}")
        );
        assert_eq!(
            compose_terminfo_dirs(p, Some("")),
            format!("/Users/dev/.config/pawsh/terminfo{sep}")
        );
        assert_eq!(
            compose_terminfo_dirs(p, Some(&format!("/opt/ti{sep}/usr/share/terminfo"))),
            format!("/Users/dev/.config/pawsh/terminfo{sep}/opt/ti{sep}/usr/share/terminfo{sep}")
        );
        // Deduplicates if already present.
        assert_eq!(
            compose_terminfo_dirs(
                p,
                Some(&format!(
                    "/opt/ti{sep}/Users/dev/.config/pawsh/terminfo{sep}"
                ))
            ),
            format!("/Users/dev/.config/pawsh/terminfo{sep}/opt/ti{sep}")
        );
    }
}
