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
