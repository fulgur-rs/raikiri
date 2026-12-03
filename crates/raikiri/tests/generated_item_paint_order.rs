//! The flex item of a flex container's `::after` paints in order-modified
//! document order (CSS Display 3 §3): with `order: -1` it paints before the
//! other items, so the item it overlaps paints over it.

use raikiri::html_to_png;

fn pixel(png: &[u8], x: u32, y: u32) -> [u8; 3] {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().expect("png header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("buffer size")];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    let i = ((y * info.width + x) * 4) as usize;
    [buffer[i], buffer[i + 1], buffer[i + 2]]
}

#[test]
fn a_generated_item_paints_in_order_modified_document_order() {
    let html = "<html><head><style>@page { size: 100px 60px } body { margin: 0 } \
                .f::after { content: \"\"; width: 40px; height: 40px; background: blue; \
                order: -1; margin-right: -30px }</style></head><body>\
                <div class=f style=\"display:flex\">\
                <div style=\"width:40px;height:40px;background:lime\"></div></div></body></html>";
    let png = html_to_png(html.as_bytes()).expect("render");
    // The `::after` comes first, from 0 to 40; the lime item overlaps it
    // from 10 and paints over it.
    assert_eq!(pixel(&png, 5, 20), [0, 0, 255]);
    assert_eq!(pixel(&png, 15, 20), [0, 255, 0]);
    assert_eq!(pixel(&png, 45, 20), [0, 255, 0]);
}

/// The item of a `::before` with a width and an aspect ratio still stretches
/// across a taller line, and its background fills it.
#[test]
fn a_generated_item_with_an_aspect_ratio_stretches() {
    let html = "<html><head><style>@page { size: 100px 60px } body { margin: 0 } \
                .f::before { content: \"\"; width: 40px; aspect-ratio: 2; background: blue }\
                </style></head><body><div class=f style=\"display:flex;height:50px\">\
                <div style=\"width:10px\"></div></div></body></html>";
    let png = html_to_png(html.as_bytes()).expect("render");
    assert_eq!(pixel(&png, 20, 10), [0, 0, 255]);
    assert_eq!(pixel(&png, 20, 45), [0, 0, 255]);
    assert_eq!(pixel(&png, 20, 55), [255, 255, 255]);
}

/// Where it does not stretch, the item is as tall as the ratio makes it.
#[test]
fn a_generated_item_takes_the_height_its_aspect_ratio_transfers() {
    let html = "<html><head><style>@page { size: 100px 60px } body { margin: 0 } \
                .f::before { content: \"\"; width: 40px; aspect-ratio: 2; background: blue }\
                </style></head><body><div class=f style=\"display:flex;height:50px;align-items:center\">\
                <div style=\"width:10px\"></div></div></body></html>";
    let png = html_to_png(html.as_bytes()).expect("render");
    assert_eq!(pixel(&png, 20, 25), [0, 0, 255]);
    assert_eq!(pixel(&png, 20, 12), [255, 255, 255]);
    assert_eq!(pixel(&png, 20, 38), [255, 255, 255]);
}

/// The item's box fills the height the ratio gives the width the item flexes
/// to, and the height a grid item's ratio gives.
#[test]
fn a_generated_item_fills_the_height_of_its_aspect_ratio() {
    for (container, (x, y)) in [
        ("display:flex;align-items:flex-start;width:100px", (70, 35)),
        ("display:grid;grid-template-columns:100px", (35, 15)),
    ] {
        let html = format!(
            "<html><head><style>@page {{ size: 100px 60px }} body {{ margin: 0 }} \
             .f::before {{ content: \"\"; width: 40px; aspect-ratio: 2; flex-grow: 1; \
             background: blue }}</style></head><body><div class=f style=\"{container}\">\
             </div></body></html>"
        );
        let png = html_to_png(html.as_bytes()).expect("render");
        assert_eq!(pixel(&png, x, y), [0, 0, 255], "{container}");
        assert_eq!(pixel(&png, x, y + 15), [255, 255, 255], "{container}");
    }
}

/// A `display: contents` `::after` has no box, so neither its background
/// nor its border is painted around its text.
#[test]
fn display_contents_generated_content_paints_no_box() {
    let html = "<html><head><style>@page { size: 100px 60px } body { margin: 0 } \
                .f::after { content: \"xx\"; color: white; display: contents; padding: 10px; \
                border: 5px solid blue; background: blue }</style></head><body>\
                <div class=f style=\"height:40px\"></div></body></html>";
    let png = html_to_png(html.as_bytes()).expect("render");
    for (x, y) in [(2, 2), (10, 10), (30, 20)] {
        assert_eq!(pixel(&png, x, y), [255, 255, 255], "({x}, {y})");
    }
}
