//! Per-frame cost of an animated 1920x1080 composition: the work behind one
//! "seek to time t, read the pixels" step of a video renderer.
//!
//! Each frame is the same document with different inline `transform` and
//! `opacity` values. The cards carry a large soft `box-shadow`, the most
//! expensive thing to rasterize in such compositions. Stages are timed
//! separately; the raster stage is measured single-threaded, with blurred
//! shadows drawn from cached images (`raster_frame`) and analytically by
//! vello_cpu (`raster_frame_analytic_shadows`). Paint and raster are also
//! timed together, as a one-off PNG snapshot (`png_snapshot_frame`) and
//! through a reused single-threaded `FrameRenderer` (`rgba_frame`).

// cov:ignore: bench-only item; workspace tests do not instrument this target.
mod common {
    pub mod workloads;
}

use anyrender::{PaintScene, Scene};
use common::workloads;
use criterion::{BatchSize, Criterion};
use raikiri::PageBox;
use std::hint::black_box;

// cov:ignore: bench-only item; workspace tests do not instrument this target.
const WIDTH: u16 = 1920;
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const HEIGHT: u16 = 1080;

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn frame_html(frame: usize) -> String {
    let t = frame as f32 / 30.0;
    let ease = |x: f32| x.clamp(0.0, 1.0);
    let mut cards = String::new();
    for i in 0..8 {
        let p = ease(t * 1.5 - i as f32 * 0.15);
        let x = 120 + (i % 4) * 430;
        let y = 420 + (i / 4) * 280;
        cards.push_str(&format!(
            "<div class=card style=\"left:{x}px;top:{y}px;opacity:{p:.3};\
             transform:translateY({:.1}px) scale({:.3})\"><h3>Feature {i}</h3>\
             <p>Lorem ipsum dolor sit amet, consectetur adipiscing elit.</p></div>",
            (1.0 - p) * 60.0,
            0.8 + 0.2 * p
        ));
    }
    let title = ease(t * 2.0);
    format!(
        "<!doctype html><html><head><style>
@page {{ size: 1920px 1080px; margin: 0 }}
html, body {{ margin: 0; width: 1920px; height: 1080px; overflow: hidden }}
body {{ font-family: Ahem; color: white; background: linear-gradient(135deg, #1e1b4b, #4c1d95) }}
#stage {{ position: relative; width: 1920px; height: 1080px }}
h1 {{ position: absolute; left: 120px; top: 140px; margin: 0; font-size: 100px }}
.card {{ position: absolute; width: 380px; height: 230px; box-sizing: border-box; padding: 28px;
        border-radius: 24px; background: rgba(255,255,255,0.12); border: 2px solid rgba(255,255,255,0.25);
        box-shadow: 0 20px 40px rgba(0,0,0,0.35) }}
.card h3 {{ margin: 0 0 12px; font-size: 32px }}
.card p {{ margin: 0; font-size: 20px; line-height: 1.4 }}
.bar {{ position: absolute; left: 0; bottom: 0; height: 12px; width: 1920px; background: #f472b6; transform-origin: 0 0 }}
</style></head><body><div id=stage>
<h1 style=\"opacity:{title:.3};transform:translateX({:.1}px)\">FRAMES</h1>
{cards}
<div class=bar style=\"transform:scaleX({:.4})\"></div>
</div></body></html>",
        (1.0 - title) * -80.0,
        ease(t / 4.0),
    )
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn page() -> PageBox {
    let mut page = PageBox::new();
    page.width = f32::from(WIDTH);
    page.height = f32::from(HEIGHT);
    page
}

/// A single-threaded painter for one frame size, reused across frames.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn painter() -> anyrender_vello_cpu::VelloCpuScenePainter {
    anyrender_vello_cpu::VelloCpuScenePainter {
        render_ctx: vello_cpu::RenderContext::new_with(
            WIDTH,
            HEIGHT,
            vello_cpu::RenderSettings {
                num_threads: 0,
                ..Default::default()
            },
        ),
        resources: vello_cpu::Resources::new(),
    }
}

/// Rasterize `scene` into `buffer` with `painter`.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn raster(
    painter: &mut anyrender_vello_cpu::VelloCpuScenePainter,
    scene: Scene,
    buffer: &mut [u8],
    shadow_images: bool,
) {
    painter.render_ctx.reset();
    if shadow_images {
        raikiri_paint::ShadowImageScene::new(painter).append_scene(scene, Default::default());
    } else {
        painter.append_scene(scene, Default::default());
    }
    painter.render_ctx.flush();
    painter.render_ctx.render(
        vello_cpu::PixmapMut::new(WIDTH, HEIGHT, buffer).expect("buffer fits the frame"),
        &mut painter.resources,
    );
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn bench_frames(c: &mut Criterion) {
    let resources = workloads::resources();
    let page = page();
    // Mid-animation: every card is partly faded in and moving.
    let html = frame_html(20);
    let (mut document, cascade) = workloads::single_page_input(&html, &resources);
    raikiri_dom::layout_single_page(&mut document.dom, &cascade, page).expect("layout");
    let mut recorded = Scene::new();
    raikiri_paint::paint_single_page(&mut recorded, &document.dom, &cascade, page).expect("paint");
    let shadows = recorded
        .commands
        .iter()
        .filter(|command| matches!(command, anyrender::recording::RenderCommand::BoxShadow(_)))
        .count();
    assert_eq!(shadows, 8, "every card paints its shadow");
    // Both raster paths draw the same frame.
    let mut analytic = vec![0; usize::from(WIDTH) * usize::from(HEIGHT) * 4];
    let mut images = analytic.clone();
    raster(&mut painter(), recorded.clone(), &mut analytic, false);
    raster(&mut painter(), recorded.clone(), &mut images, true);
    let differing = analytic
        .iter()
        .zip(&images)
        .filter(|(a, b)| a.abs_diff(**b) > 3)
        .count();
    assert_eq!(differing, 0, "shadow images match the analytic shadows");

    let mut group = c.benchmark_group("frame_seek");
    group.sample_size(20);
    group.bench_function("parse_cascade_frame", |b| {
        b.iter(|| black_box(workloads::single_page_input(&html, &resources)))
    });
    group.bench_function("layout_frame", |b| {
        b.iter_batched_ref(
            || workloads::single_page_input(&html, &resources),
            |(document, cascade)| {
                raikiri_dom::layout_single_page(&mut document.dom, cascade, page).expect("layout")
            },
            BatchSize::LargeInput,
        )
    });
    group.bench_function("paint_frame", |b| {
        b.iter(|| {
            let mut scene = Scene::new();
            raikiri_paint::paint_single_page(&mut scene, &document.dom, &cascade, page)
                .expect("paint");
            black_box(scene)
        })
    });
    for (name, shadow_images) in [
        ("raster_frame", true),
        ("raster_frame_analytic_shadows", false),
    ] {
        let mut painter = painter();
        group.bench_function(name, |b| {
            b.iter_batched(
                || recorded.clone(),
                |scene| raster(&mut painter, scene, &mut images, shadow_images),
                BatchSize::LargeInput,
            )
        });
    }
    // Paint and raster end to end: a one-off PNG snapshot (fresh render
    // context, vello's default worker threads, PNG encoding) against a reused
    // single-threaded frame renderer writing RGBA.
    let scene = raikiri::build_page_scene(&document.dom, &cascade, page);
    group.bench_function("png_snapshot_frame", |b| {
        b.iter(|| black_box(scene.rasterize(&document.dom, &cascade, page).expect("png")))
    });
    let mut renderer = raikiri::FrameRenderer::new(page, 0).expect("frame renderer");
    // The frame is opaque, so its straight RGBA equals the premultiplied
    // raster above.
    let mut rgba = vec![0; renderer.buffer_len()];
    renderer
        .render(&scene, &document.dom, &cascade, &mut rgba)
        .expect("frame");
    assert!(rgba == images, "the frame renderer draws the same frame");
    group.bench_function("rgba_frame", |b| {
        b.iter(|| {
            renderer
                .render(&scene, &document.dom, &cascade, black_box(&mut rgba))
                .expect("frame")
        })
    });
    group.finish();
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn main() {
    let mut c = Criterion::default().configure_from_args();
    bench_frames(&mut c);
    c.final_summary();
}
