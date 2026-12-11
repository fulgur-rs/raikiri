//! A table in the collapsing border model has no padding (CSS 2.1 §17.6.2),
//! so its content box is its border box less its border: a background clipped
//! to the content box reaches the table's edges, whatever padding the table
//! states. The separated model keeps the padding, and the clipped background
//! stays inside it.

use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{
    LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_paint::paint_single_page_with_origin_and_page;

const WIDTH: usize = 100;
const HEIGHT: usize = 60;

/// Paint the first page of a table styled by `table_style` around a 40×20
/// cell, at (10, 10) on a 100×60 page, and return the RGBA pixels.
fn raster(table_style: &str) -> Vec<u8> {
    let resources = RenderResources::new();
    let html = format!(
        "<!doctype html><style>@page{{size:{WIDTH}px {HEIGHT}px;margin:0}}\
         body{{margin:10px}}td{{padding:0;width:40px;height:20px}}</style>\
         <table style=\"{table_style}\"><tr><td></td></tr></table>"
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
    paint_single_page_with_origin_and_page(
        &mut scene,
        doc,
        cascade,
        page_box,
        origin,
        page.index(),
        result.page_count(),
        false,
    )
    .unwrap();
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        WIDTH as u32,
        HEIGHT as u32,
    )
}

/// The RGB of the pixel at (`x`, `y`).
fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let index = (y * WIDTH + x) * 4;
    [pixels[index], pixels[index + 1], pixels[index + 2]]
}

const WHITE: [u8; 3] = [255, 255, 255];
const GREEN: [u8; 3] = [0, 128, 0];

#[test]
fn a_collapsing_table_clips_its_content_background_at_its_edges() {
    let pixels = raster(
        "border-collapse:collapse;padding:10px;background:green;background-clip:content-box",
    );
    // The table is the 40×20 cell: its corners are green, and the page
    // around it white.
    assert_eq!(pixel(&pixels, 11, 11), GREEN);
    assert_eq!(pixel(&pixels, 48, 28), GREEN);
    assert_eq!(pixel(&pixels, 52, 20), WHITE);
    assert_eq!(pixel(&pixels, 30, 32), WHITE);
}

#[test]
fn a_separated_table_keeps_its_padding_out_of_the_content_background() {
    let pixels =
        raster("border-spacing:0;padding:10px;background:green;background-clip:content-box");
    // The table is 60×40 with the cell 10px inside it: the padding is white.
    assert_eq!(pixel(&pixels, 11, 11), WHITE);
    assert_eq!(pixel(&pixels, 21, 21), GREEN);
    assert_eq!(pixel(&pixels, 58, 38), GREEN);
    assert_eq!(pixel(&pixels, 65, 45), WHITE);
}
