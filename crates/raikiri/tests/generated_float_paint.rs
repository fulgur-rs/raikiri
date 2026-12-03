//! A floated `::before` or `::after` of a block container with block-level
//! children paints where it floats: its background over the backgrounds of
//! the blocks beside it, and translucent with its `opacity`.

use raikiri::html_to_png;

fn pixel(png: &[u8], x: u32, y: u32) -> [u8; 3] {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().expect("png header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("buffer size")];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    let i = ((y * info.width + x) * 4) as usize;
    [buffer[i], buffer[i + 1], buffer[i + 2]]
}

fn render(style: &str, body: &str) -> Vec<u8> {
    let html = format!(
        "<html><head><style>@page {{ size: 100px 60px; margin: 0 }} body {{ margin: 0 }} \
         {style}</style></head><body>{body}</body></html>"
    );
    html_to_png(html.as_bytes()).expect("render")
}

#[test]
fn a_floated_pseudo_element_paints_over_the_block_beside_it() {
    let png = render(
        ".w::before { content: \"\"; float: left; width: 30px; height: 20px; \
         background: blue; border: 3px solid red; margin: 5px }",
        "<div class=w><div style=\"height:40px;background:lime\"></div></div>",
    );
    assert_eq!(pixel(&png, 6, 15), [255, 0, 0]);
    assert_eq!(pixel(&png, 20, 15), [0, 0, 255]);
    assert_eq!(pixel(&png, 2, 15), [0, 255, 0]);
    assert_eq!(pixel(&png, 50, 15), [0, 255, 0]);
}

#[test]
fn a_floated_pseudo_element_composites_with_its_opacity() {
    let png = render(
        ".w::after { content: \"\"; float: right; width: 30px; height: 20px; \
         background: blue; opacity: 0.5 }",
        "<div class=w><div style=\"height:10px\"></div></div>\
         <div style=\"height:40px;background:lime\"></div>",
    );
    // The `::after` floats below the last child, over the lime block.
    let [r, g, b] = pixel(&png, 85, 20);
    assert_eq!(r, 0);
    assert!(
        (120..=135).contains(&g) && (120..=135).contains(&b),
        "{g} {b}"
    );
    assert_eq!(pixel(&png, 85, 5), [255, 255, 255]);
}

#[test]
fn a_floated_pseudo_element_of_a_paragraph_paints_where_its_lines_wrap_around_it() {
    let png = render(
        ".w::before { content: \"\"; float: left; width: 30px; height: 20px; \
         background: blue; opacity: 0.5 }",
        "<div class=w style=\"background:lime\">\
         <span style=\"display:inline-block;width:20px;height:10px;background:red\"></span></div>",
    );
    // The float takes the line start; the inline block sits after it.
    let [r, g, b] = pixel(&png, 10, 5);
    assert_eq!(r, 0);
    assert!((120..=135).contains(&b) && g > 100, "{g} {b}");
    assert_eq!(pixel(&png, 40, 5), [255, 0, 0]);
    assert_eq!(pixel(&png, 60, 5), [0, 255, 0]);
}
