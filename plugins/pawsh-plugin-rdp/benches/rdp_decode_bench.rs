use criterion::{Criterion, criterion_group, criterion_main};
use ironrdp_graphics::pointer::DecodedPointer;
use ironrdp_pdu::geometry::InclusiveRectangle;
use pawsh_core::{DesktopBackBuffer, DesktopFramebuffer, DesktopInputEvent, DesktopMouseButtons};
use pawsh_plugin_rdp::config::RdpKeyboardMode;
use pawsh_plugin_rdp::rdp::framebuffer::{
    DirtyRegionAccumulator, MAX_DISJOINT_DIRTY_RECTS, convert_rdp_pointer_to_cursor,
    new_bgra_decoded_image, sync_decoded_image_to_backbuffer,
};
use pawsh_plugin_rdp::rdp::input::RdpInputTranslator;
use std::hint::black_box;

fn bench_dirty_rect_coalescing(c: &mut Criterion) {
    let rects: Vec<InclusiveRectangle> = (0..100u16)
        .map(|i| {
            let x = (i % 10) * 180;
            let y = (i / 10) * 100;
            InclusiveRectangle {
                left: x,
                top: y,
                right: x + 64,
                bottom: y + 64,
            }
        })
        .collect();

    let mut acc = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);
    c.bench_function("rdp_dirty_rect_coalesce_100", |b| {
        b.iter(|| {
            acc.clear();
            for r in &rects {
                acc.push_inclusive(black_box(r), 1920, 1080);
            }
            black_box(acc.len())
        });
    });
}

fn bench_bgra_dirty_blit_256x256(c: &mut Criterion) {
    let image = new_bgra_decoded_image(1920, 1080);
    let mut back = DesktopBackBuffer::new(1920, 1080);
    let fb = DesktopFramebuffer::new(1920, 1080);
    let mut dirty = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);
    let rect = InclusiveRectangle {
        left: 512,
        top: 384,
        right: 767,
        bottom: 639,
    };

    c.bench_function("rdp_bgra_dirty_blit_256x256_on_1080p", |b| {
        b.iter(|| {
            dirty.push_inclusive(black_box(&rect), 1920, 1080);
            let n = sync_decoded_image_to_backbuffer(&image, &mut back, &mut dirty);
            let frame_gen = back.commit_to(&fb);
            black_box((n, frame_gen))
        });
    });
}

fn bench_bgra_full_frame_1080p(c: &mut Criterion) {
    let image = new_bgra_decoded_image(1920, 1080);
    let mut back = DesktopBackBuffer::new(1920, 1080);
    let fb = DesktopFramebuffer::new(1920, 1080);
    let mut dirty = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);

    c.bench_function("rdp_bgra_full_frame_1920x1080", |b| {
        b.iter(|| {
            dirty.mark_full();
            let n = sync_decoded_image_to_backbuffer(&image, &mut back, &mut dirty);
            let frame_gen = back.commit_to(&fb);
            black_box((n, frame_gen))
        });
    });
}

fn bench_input_coalesce_1000_moves(c: &mut Criterion) {
    let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Auto, true, false);
    let batch: Vec<DesktopInputEvent> = (0..1000u16)
        .map(|i| DesktopInputEvent::PointerMove {
            x: i,
            y: i / 2,
            buttons: DesktopMouseButtons::empty(),
        })
        .collect();
    let mut out = Vec::with_capacity(64);

    c.bench_function("rdp_input_coalesce_1000_mouse_moves", |b| {
        b.iter(|| {
            tr.translate_batch(black_box(&batch), &mut out);
            black_box(out.len())
        });
    });
}

fn bench_pointer_rgba_to_bgra(c: &mut Criterion) {
    let ptr = DecodedPointer {
        width: 32,
        height: 32,
        hotspot_x: 0,
        hotspot_y: 0,
        bitmap_data: vec![0x7F; 32 * 32 * 4],
    };
    c.bench_function("rdp_pointer_32x32_rgba_to_bgra", |b| {
        b.iter(|| black_box(convert_rdp_pointer_to_cursor(black_box(&ptr))));
    });
}

criterion_group!(
    benches,
    bench_dirty_rect_coalescing,
    bench_bgra_dirty_blit_256x256,
    bench_bgra_full_frame_1080p,
    bench_input_coalesce_1000_moves,
    bench_pointer_rgba_to_bgra
);
criterion_main!(benches);
