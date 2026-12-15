use std::sync::Arc;

use super::*;
use crate::{LimitKind, build_cascaded, build_page_scene};
use raikiri_html::{ParseOptions, parse};
use raikiri_traits::{DecodedImage, ImagePixelSource};

fn page_box(width: f32, height: f32) -> PageBox {
    let mut page_box = PageBox::new();
    page_box.width = width;
    page_box.height = height;
    page_box
}

fn laid_out(html: &str, page_box: PageBox) -> (Document, CascadeResult) {
    let uncascaded = parse(html.as_bytes(), &ParseOptions::new()).expect("parse Ok");
    let cascade = build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut dom = uncascaded.dom;
    raikiri_dom::layout_single_page(&mut dom, &cascade, page_box).expect("layout Ok");
    (dom, cascade)
}

/// The straight RGBA pixels of a PNG.
fn png_pixels(png: &[u8]) -> Vec<u8> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("PNG size")];
    let info = reader.next_frame(&mut pixels).expect("PNG data");
    pixels.truncate(info.buffer_size());
    pixels
}

const FRAME: &str = "<style>body{margin:0}\
    div{position:absolute;left:10px;top:12px;width:40px;height:20px;background:teal;\
    border-radius:6px;box-shadow:0 4px 8px rgba(0,0,0,.5);opacity:.7}</style>\
    <div></div><p style='margin-top:50px'>Hi</p>";

#[test]
fn frames_match_the_png_snapshot_across_reuse() {
    let page_box = page_box(96.0, 80.0);
    for threads in [0, 2] {
        let mut renderer = FrameRenderer::new(page_box, threads).expect("renderer");
        assert_eq!((renderer.width(), renderer.height()), (96, 80));
        assert_eq!(renderer.buffer_len(), 96 * 80 * 4);
        let mut rgba = vec![0; renderer.buffer_len()];
        // Each frame must not keep anything of the one before it.
        for left in [10, 30, 10] {
            let html = FRAME.replace("left:10px", &format!("left:{left}px"));
            let (dom, cascade) = laid_out(&html, page_box);
            let scene = build_page_scene(&dom, &cascade, page_box);
            renderer
                .render(&scene, &dom, &cascade, &mut rgba)
                .expect("frame renders");
            let png = scene
                .rasterize(&dom, &cascade, page_box)
                .expect("snapshot renders");
            assert!(
                rgba == png_pixels(&png),
                "{threads} threads, left {left}px: frame differs from the PNG"
            );
        }
    }
}

#[test]
fn demultiply_rounds_like_the_png_encoder() {
    let mut pixels = [
        [10, 20, 30, 255],
        [0, 0, 0, 0],
        [64, 32, 0, 128],
        [1, 1, 1, 3],
    ]
    .concat();
    demultiply(&mut pixels);
    assert_eq!(
        pixels,
        [
            [10, 20, 30, 255],
            [0, 0, 0, 0],
            [128, 64, 0, 128],
            [85, 85, 85, 3]
        ]
        .concat()
    );
}

#[test]
fn frames_draw_images_like_the_png_snapshot() {
    struct Blue;
    impl ImagePixelSource for Blue {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            Some(Arc::new(DecodedImage::new(
                4,
                4,
                [0, 0, 255, 255].repeat(16),
            )))
        }
    }
    let page_box = page_box(64.0, 48.0);
    let html = "<style>body{margin:0}</style>\
        <img src='https://images.test/blue.png' style='display:block;width:20px;height:10px'>";
    let (dom, cascade) = laid_out(html, page_box);
    let scene = build_page_scene(&dom, &cascade, page_box);
    let mut renderer = FrameRenderer::new(page_box, 0).expect("renderer");
    let mut rgba = vec![0; renderer.buffer_len()];
    renderer
        .render_with_images(&dom, &cascade, &Blue, &mut rgba)
        .expect("frame renders");
    let png = scene
        .rasterize_with_images(&dom, &cascade, page_box, &Blue)
        .expect("snapshot renders");
    assert!(rgba == png_pixels(&png));
    assert_eq!(rgba[(5 * 64 + 5) * 4..][..4], [0, 0, 255, 255]);
}

#[test]
fn a_buffer_of_the_wrong_size_is_rejected() {
    let page_box = page_box(16.0, 8.0);
    let (dom, cascade) = laid_out("<p>Hi</p>", page_box);
    let scene = build_page_scene(&dom, &cascade, page_box);
    let mut renderer = FrameRenderer::new(page_box, 0).expect("renderer");
    let mut rgba = vec![7; renderer.buffer_len() - 4];
    let error = renderer
        .render(&scene, &dom, &cascade, &mut rgba)
        .expect_err("short buffer");
    assert!(
        matches!(&error, RenderError::Configuration(message) if message.contains("16x8")),
        "{error:?}"
    );
    assert!(rgba.iter().all(|byte| *byte == 7), "nothing was written");
}

#[test]
fn page_boxes_past_the_raster_budget_are_rejected() {
    let error = FrameRenderer::new(page_box(crate::MAX_RASTER_EDGE as f32 + 1.0, 1.0), 0)
        .err()
        .expect("oversized page box");
    assert!(matches!(
        error,
        RenderError::LimitExceeded {
            kind: LimitKind::RasterEdge,
            ..
        }
    ));
    assert!(matches!(
        FrameRenderer::new(page_box(f32::NAN, 1.0), 0).err(),
        Some(RenderError::Configuration(_))
    ));
}
