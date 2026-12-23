use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pawsh_core::DesktopRect;
use pawsh_plugin_vnc::rfb::damage::DamageCoalescer;
use pawsh_plugin_vnc::rfb::encodings::FramebufferTarget;
use pawsh_plugin_vnc::rfb::pixel::{PixelConverter, RfbPixelFormat};
use pawsh_plugin_vnc::rfb::zrle::decode_trle_tiles;
use std::hint::black_box;

fn bench_pixel_blit_and_conversion(c: &mut Criterion) {
    let mut group = c.benchmark_group("vnc_pixel_blit");

    // 1. 256x256 dirty rect 32-bit BGRA8 native blit into 1920x1080 framebuffer (target: <150 us, 0 allocs)
    let fb_w: usize = 1920;
    let fb_h: usize = 1080;
    let mut fb = vec![0u8; fb_w * fb_h * 4];
    let dirty_src = vec![0x5Au8; 256 * 256 * 4];
    let conv32 = PixelConverter::new(RfbPixelFormat::bgra32_le());

    group.throughput(Throughput::Bytes((256 * 256 * 4) as u64));
    group.bench_function(BenchmarkId::new("bgra32_dirty_256x256", "1080p"), |b| {
        b.iter(|| {
            conv32.blit_raw_rect_to_fb(
                black_box(&dirty_src),
                320,
                180,
                256,
                256,
                fb_w,
                black_box(&mut fb),
            );
        });
    });

    // 2. Full-frame 1920x1080 32-bit BGRA8 blit (target: <1.5 ms)
    let full_src = vec![0x42u8; fb_w * fb_h * 4];
    group.throughput(Throughput::Bytes((fb_w * fb_h * 4) as u64));
    group.bench_function(BenchmarkId::new("bgra32_full_frame", "1080p"), |b| {
        b.iter(|| {
            conv32.blit_raw_rect_to_fb(
                black_box(&full_src),
                0,
                0,
                1920,
                1080,
                fb_w,
                black_box(&mut fb),
            );
        });
    });

    // 3. 256x256 16-bit RGB565 LUT blit
    let conv16 = PixelConverter::new(RfbPixelFormat::rgb565_le());
    let src16 = vec![0xE0u8; 256 * 256 * 2];
    group.throughput(Throughput::Bytes((256 * 256 * 4) as u64));
    group.bench_function(BenchmarkId::new("rgb565_lut_256x256", "1080p"), |b| {
        b.iter(|| {
            conv16.blit_raw_rect_to_fb(
                black_box(&src16),
                128,
                128,
                256,
                256,
                fb_w,
                black_box(&mut fb),
            );
        });
    });

    // 4. 256x256 8-bit RGB332 LUT blit
    let conv8 = PixelConverter::new(RfbPixelFormat::rgb332());
    let src8 = vec![0xABu8; 256 * 256];
    group.bench_function(BenchmarkId::new("rgb332_lut_256x256", "1080p"), |b| {
        b.iter(|| {
            conv8.blit_raw_rect_to_fb(
                black_box(&src8),
                128,
                128,
                256,
                256,
                fb_w,
                black_box(&mut fb),
            );
        });
    });

    // 5. Overlap-safe CopyRect 1280x720 scroll shift
    group.throughput(Throughput::Bytes((1280 * 720 * 4) as u64));
    group.bench_function(BenchmarkId::new("copy_rect_scroll", "720p"), |b| {
        b.iter(|| {
            let mut target = FramebufferTarget::new(1920, 1080, black_box(&mut fb));
            target.copy_rect(0, 32, 0, 0, 1280, 720);
        });
    });

    group.finish();
}

fn bench_damage_coalescer(c: &mut Criterion) {
    let mut dmg = DamageCoalescer::new(1920, 1080);
    let rects: Vec<DesktopRect> = (0..100u32)
        .map(|i| DesktopRect {
            x: (i % 20) * 64,
            y: (i / 20) * 64,
            width: 64,
            height: 64,
        })
        .collect();

    c.bench_function("vnc_damage_coalesce_100_rects", |b| {
        b.iter(|| {
            dmg.clear();
            for &r in black_box(&rects) {
                dmg.push(r);
            }
            black_box(dmg.rects().len());
        });
    });
}

fn bench_zrle_tile_decode(c: &mut Criterion) {
    let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
    let mut fb = vec![0u8; 256 * 256 * 4];
    // 16 tiles (4x4 of 64x64): alternating solid + 2-color packed palette
    let mut tile_stream = Vec::new();
    for i in 0..16u8 {
        if i % 2 == 0 {
            tile_stream.push(1); // solid
            tile_stream.extend_from_slice(&[i.wrapping_mul(17), 128, 255 - i]);
        } else {
            tile_stream.push(2); // 2-color packed 1bpp
            tile_stream.extend_from_slice(&[10, 20, 30]);
            tile_stream.extend_from_slice(&[200, 210, 220]);
            tile_stream.extend(std::iter::repeat_n(0b1010_1010u8, 8 * 64));
        }
    }

    c.bench_function("vnc_trle_256x256_mixed_tiles", |b| {
        b.iter(|| {
            let mut target = FramebufferTarget::new(256, 256, black_box(&mut fb));
            let _ = decode_trle_tiles(black_box(&tile_stream), 0, 0, 256, 256, &conv, &mut target);
        });
    });
}

criterion_group!(
    benches,
    bench_pixel_blit_and_conversion,
    bench_damage_coalescer,
    bench_zrle_tile_decode
);
criterion_main!(benches);
