//! `background-blend-mode` (CSS Compositing and Blending 1 §3.4.3): each
//! background layer blends with the layers and the color under it, and the
//! background is an isolated group, so it never blends with what is painted
//! under the box.

use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{
    FontCollectionBuilder, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults,
    RenderResources, layout, parse_html_with_resources,
};

const LIME: [u8; 3] = [0, 255, 0];
const RED: [u8; 3] = [255, 0, 0];

/// A solid red layer: red `difference` yellow is lime.
const RED_LAYER: &str = "linear-gradient(#f00, #f00)";

/// Paint `body` on a 50×50 page without margins and return the RGBA pixels.
fn raster(body: &str) -> Vec<u8> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:50px 50px;margin:0}}body{{margin:0}}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    let page = result.page(0).expect("the page exists");
    let (doc, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    raikiri_paint::paint_single_page_with_origin(&mut scene, doc, cascade, page_box, origin)
        .unwrap();
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        50,
        50,
    )
}

fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let index = (y * 50 + x) * 4;
    [pixels[index], pixels[index + 1], pixels[index + 2]]
}

#[test]
fn a_layer_blends_with_the_layer_under_it() {
    let pixels = raster(&format!(
        "<div style='width:20px;height:20px;background-image:{RED_LAYER},\
         linear-gradient(#ff0, #ff0);background-color:blue;\
         background-blend-mode:difference, normal'></div>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), LIME);
}

#[test]
fn a_single_layer_blends_with_the_background_color() {
    let pixels = raster(&format!(
        "<div style='width:20px;height:20px;background:{RED_LAYER} #ff0;\
         background-blend-mode:difference'></div>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), LIME);
}

#[test]
fn the_blend_mode_list_repeats_over_the_layers() {
    // Three red layers over yellow, all `difference`: yellow, lime, yellow,
    // lime.
    let pixels = raster(&format!(
        "<div style='width:20px;height:20px;\
         background:{RED_LAYER},{RED_LAYER},{RED_LAYER} #ff0;\
         background-blend-mode:difference'></div>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), LIME);
}

#[test]
fn the_background_does_not_blend_with_what_is_under_the_box() {
    // Without a color under it, the red layer blends with nothing: the
    // yellow box around it stays out of the group.
    let pixels = raster(&format!(
        "<div style='background:#ff0;padding:5px'><div style='width:20px;height:20px;\
         background-image:{RED_LAYER};background-blend-mode:difference'></div></div>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), RED);
}

#[test]
fn a_layer_with_a_normal_blend_mode_paints_over_the_others() {
    let pixels = raster(&format!(
        "<div style='width:20px;height:20px;background:{RED_LAYER},\
         linear-gradient(#ff0, #ff0);background-blend-mode:normal, difference'></div>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), RED);
}

#[test]
fn the_canvas_background_blends_with_the_canvas_color() {
    let pixels = raster(&format!(
        "<style>html{{background:{RED_LAYER} #ff0;background-blend-mode:difference}}</style><p>x</p>"
    ));
    assert_eq!(pixel(&pixels, 25, 45), LIME);
}

#[test]
fn an_inline_box_background_blends_too() {
    let pixels = raster(&format!(
        "<p style='margin:0;font:20px/20px Ahem;color:transparent'>\
         <span style='background:{RED_LAYER} #ff0;background-blend-mode:difference'>X</span></p>"
    ));
    assert_eq!(pixel(&pixels, 10, 10), LIME);
}

#[test]
fn the_page_background_blends_with_the_page_color() {
    let pixels = raster(&format!(
        "<style>@page{{background:{RED_LAYER} #ff0;background-blend-mode:difference}}</style>\
         <p>x</p>"
    ));
    assert_eq!(pixel(&pixels, 25, 45), LIME);
}

#[test]
fn runs_split_by_a_text_clip_still_blend_with_one_another() {
    // The top layer is not clipped to the text; under it, a text-clipped
    // layer and then a yellow layer. Away from the glyphs, the top layer
    // blends with the yellow one across the text-clipped run.
    let pixels = raster(&format!(
        "<div style='width:40px;height:40px;font:10px/10px Ahem;color:transparent;\
         background:{RED_LAYER},linear-gradient(blue, blue) text,linear-gradient(#ff0, #ff0);\
         background-blend-mode:difference, normal, normal'>X</div>"
    ));
    assert_eq!(pixel(&pixels, 30, 30), LIME);
}

#[test]
fn runs_split_by_a_text_clip_stay_out_of_what_is_under_the_box() {
    let pixels = raster(&format!(
        "<div style='background:#ff0;padding:5px'><div style='width:30px;height:30px;\
         font:10px/10px Ahem;color:transparent;\
         background:{RED_LAYER},linear-gradient(blue, blue) text;\
         background-blend-mode:difference, normal'>X</div></div>"
    ));
    assert_eq!(pixel(&pixels, 25, 25), RED);
}
