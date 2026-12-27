//! Focused Criterion benchmarks for Pawsh's terminal hot paths used by CI benchmark
//! regression detection (`scripts/check-bench-regression.py`):
//! - `vt_parse_throughput`: mixed ASCII + SGR truecolor VT stream throughput
//! - `osc133_scan`: streaming OSC 133/7/9/99 semantic prompt & notification parsing
//! - `search_soft_wrap`: SIMD chunked search across soft-wrapped scrollback lines
//! - `zmodem_crc_escape`: ZMODEM CRC-16/CRC-32 + ZDLE subpacket encode/decode

use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pawsh_core::{SearchQuery, TerminalSize};
use pawsh_term::transfer::zmodem::{
    ZCRCG, encode_data_subpacket, fuzz_decode_zmodem_subpacket, zdle_escape_byte,
};
use pawsh_term::transfer::{crc16_xmodem, crc32_ieee};
use pawsh_term::{SearchIndex, TerminalEngine};

fn build_vt_stream(target_bytes: usize) -> Vec<u8> {
    let mut out = String::with_capacity(target_bytes + 256);
    let mut i = 0u32;
    while out.len() < target_bytes {
        let _ = write!(
            out,
            "\x1b[1;38;2;{};{};{}m[{i:05}]\x1b[0m INFO pawsh::engine: frame={i} status=ok \x1b[32m200\x1b[0m\r\n",
            40 + (i * 19) % 180,
            60 + (i * 31) % 160,
            80 + (i * 47) % 140,
        );
        i = i.wrapping_add(1);
    }
    let mut bytes = out.into_bytes();
    bytes.truncate(target_bytes);
    bytes
}

fn build_osc133_stream(blocks: usize) -> Vec<u8> {
    let mut out = String::with_capacity(blocks * 220);
    for i in 0..blocks {
        if i % 8 == 0 {
            let _ = write!(out, "\x1b]7;file://localhost/workspace/crate_{i:03}\x07");
        }
        let code = i32::from(i % 11 == 0);
        let _ = write!(
            out,
            "\x1b]133;A\x07dev@pawsh:~/repo$ \x1b]133;B\x07cargo test -p pkg_{i:03}\r\n\
             \x1b]133;C\x07test result: ok. 12 passed; 0 failed (case={i})\r\n\
             \x1b]133;D;{code}\x07"
        );
    }
    out.into_bytes()
}

fn build_soft_wrap_engine(cols: u16, rows: u16, logical_lines: usize) -> TerminalEngine {
    let mut engine = TerminalEngine::new(TerminalSize::new(cols, rows), logical_lines * 4);
    let mut chunk = String::with_capacity(64 * 1024);
    for i in 0..logical_lines {
        let token = if i % 40 == 7 {
            "SOFT_WRAP_SENTINEL_BOUNDARY_TOKEN_42"
        } else {
            "regular_diagnostic_payload_segment_00"
        };
        // Exceeds 80 columns so every logical line wraps across multiple physical grid rows,
        // placing the target token right across the column-80 wrap boundary.
        let _ = write!(
            chunk,
            "[{i:05}] pawsh_soft_wrap_benchmark_prefix_padding_0123456789abcdef__{token}__tail_{i:05}\r\n"
        );
        if chunk.len() >= 48 * 1024 {
            engine.process_bytes(chunk.as_bytes());
            chunk.clear();
        }
    }
    if !chunk.is_empty() {
        engine.process_bytes(chunk.as_bytes());
    }
    engine
}

fn bench_vt_parse_throughput(c: &mut Criterion) {
    let mut group = c.benchmark_group("vt_parse_throughput");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(900));
    group.sample_size(20);

    let payload = build_vt_stream(512 * 1024);
    group.throughput(Throughput::Bytes(payload.len() as u64));
    let mut engine = TerminalEngine::new(TerminalSize::new(120, 40), 4_000);
    group.bench_with_input(
        BenchmarkId::new("mixed_sgr", "512k"),
        &payload,
        |b, data| {
            b.iter(|| {
                for chunk in data.chunks(16 * 1024) {
                    engine.process_bytes(black_box(chunk));
                }
                black_box(engine.generation())
            });
        },
    );
    group.finish();
}

fn bench_osc133_scan(c: &mut Criterion) {
    let mut group = c.benchmark_group("osc133_scan");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(900));
    group.sample_size(20);

    let stream = build_osc133_stream(400);
    group.throughput(Throughput::Bytes(stream.len() as u64));
    group.bench_with_input(
        BenchmarkId::new("semantic_blocks", "400"),
        &stream,
        |b, data| {
            b.iter(|| {
                let mut engine = TerminalEngine::new(TerminalSize::new(100, 30), 4_000);
                for chunk in data.chunks(2048) {
                    engine.process_bytes(black_box(chunk));
                }
                black_box((engine.command_blocks().len(), engine.cwd().is_some()))
            });
        },
    );
    group.finish();
}

fn bench_search_soft_wrap(c: &mut Criterion) {
    let mut group = c.benchmark_group("search_soft_wrap");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(900));
    group.sample_size(20);

    let engine = build_soft_wrap_engine(80, 24, 6_000);
    let mut index = SearchIndex::new();
    index.sync_from_engine(&engine);
    let cancel = AtomicU64::new(1);

    let literal_q = SearchQuery {
        pattern: "SOFT_WRAP_SENTINEL_BOUNDARY_TOKEN_42".to_string(),
        case_sensitive: true,
        whole_word: false,
        use_regex: false,
    };
    let regex_q = SearchQuery {
        pattern: r"SOFT_WRAP_SENTINEL_[A-Z]+_TOKEN_\d+".to_string(),
        case_sensitive: false,
        whole_word: false,
        use_regex: true,
    };

    group.bench_function("literal_cross_wrap", |b| {
        b.iter(|| {
            let snap = index
                .execute_query(black_box(&literal_q), &cancel, 1)
                .expect("soft-wrap literal query must finish");
            black_box(snap.matches.len())
        });
    });

    group.bench_function("regex_cross_wrap", |b| {
        b.iter(|| {
            let snap = index
                .execute_query(black_box(&regex_q), &cancel, 1)
                .expect("soft-wrap regex query must finish");
            black_box(snap.matches.len())
        });
    });
    group.finish();
}

fn bench_zmodem_crc_escape(c: &mut Criterion) {
    let mut group = c.benchmark_group("zmodem_crc_escape");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(900));
    group.sample_size(25);

    // Deterministic 16 KiB payload with frequent ZDLE/XON/XOFF/CR/@ escape triggers.
    let payload: Vec<u8> = (0u32..16_384)
        .map(|i| match i % 16 {
            0 => 0x18,
            1 => 0x11,
            2 => 0x13,
            3 => 0x0D,
            4 => b'@',
            5 => 0x7F,
            6 => 0xFF,
            _ => u8::try_from((i.wrapping_mul(73) ^ (i >> 3)) & 0xFF).unwrap_or(0),
        })
        .collect();
    let encoded_crc32 = encode_data_subpacket(&payload, ZCRCG, true);

    group.throughput(Throughput::Bytes(payload.len() as u64));
    group.bench_function("crc16_xmodem_16k", |b| {
        b.iter(|| black_box(crc16_xmodem(black_box(&payload))));
    });
    group.bench_function("crc32_ieee_16k", |b| {
        b.iter(|| black_box(crc32_ieee(black_box(&payload))));
    });
    group.bench_function("zdle_escape_16k", |b| {
        let mut scratch = Vec::with_capacity(payload.len() * 2);
        b.iter(|| {
            scratch.clear();
            let mut prev = 0u8;
            for &byte in black_box(&payload) {
                zdle_escape_byte(byte, prev, &mut scratch);
                prev = byte;
            }
            black_box(scratch.len())
        });
    });
    group.bench_function("subpacket_roundtrip_crc32_16k", |b| {
        b.iter(|| {
            let wire = encode_data_subpacket(black_box(&payload), ZCRCG, true);
            let decoded = fuzz_decode_zmodem_subpacket(black_box(&wire), true);
            black_box((wire.len(), decoded.map(|(p, _)| p.len())))
        });
    });
    group.bench_function("subpacket_decode_crc32_16k", |b| {
        b.iter(|| {
            let decoded = fuzz_decode_zmodem_subpacket(black_box(&encoded_crc32), true);
            black_box(decoded.map(|(p, _)| p.len()))
        });
    });
    group.finish();
}

criterion_group!(
    hot_paths,
    bench_vt_parse_throughput,
    bench_osc133_scan,
    bench_search_soft_wrap,
    bench_zmodem_crc_escape
);
criterion_main!(hot_paths);
