//! An `inline-block` `::before` or `::after` with content paints as the
//! atomic inline it lays out as: its background fills its own box, sized by
//! its `width` and `height`, with its text inside.

use raikiri::html_to_png;

fn pixels(png: &[u8]) -> (u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().expect("png header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("buffer size")];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    (info.width, buffer)
}

fn pixel(png: &[u8], x: u32, y: u32) -> [u8; 3] {
    let (width, buffer) = pixels(png);
    let i = ((y * width + x) * 4) as usize;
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
fn an_inline_block_pseudo_element_paints_its_own_box_with_its_text() {
    let png = render(
        ".s::before { display: inline-block; content: \"\\2588\"; width: 30px; height: 20px; \
         background: blue; color: red; font-size: 10px; line-height: 10px }",
        "<div style=\"line-height:10px;font-size:10px\"><span class=s></span>\
         <span style=\"display:inline-block;width:10px;height:10px;background:lime\"></span></div>",
    );
    // The box is 30px wide and 20px tall; the inline block after it sits
    // on the baseline of its first line.
    assert_eq!(pixel(&png, 25, 15), [0, 0, 255]);
    assert_eq!(pixel(&png, 35, 5), [0, 255, 0]);
    // Its text paints inside it, on its first line.
    let red = (0..10)
        .flat_map(|y| (0..30).map(move |x| (x, y)))
        .any(|(x, y)| {
            let [r, g, b] = pixel(&png, x, y);
            r > 200 && g < 80 && b < 80
        });
    assert!(red, "the pseudo-element's text paints in its box");
}

/// The box composites inside the opacity of the inline elements around it.
#[test]
fn an_inline_block_pseudo_element_paints_inside_translucent_inline_ancestors() {
    for body in [
        "<div><span class=s>A</span></div>",
        "<div><b style=\"opacity:.5\"><span class=t>A</span></b></div>",
    ] {
        let png = render(
            "body { font-size: 10px; line-height: 10px } \
             .s { opacity: .5 } .s::before, .t::before { display: inline-block; content: \"x\"; \
             width: 40px; height: 20px; background: red; color: red }",
            body,
        );
        let [r, g, b] = pixel(&png, 20, 15);
        assert!(
            r > 240 && (120..=135).contains(&g) && (120..=135).contains(&b),
            "{body}: {r} {g} {b}"
        );
    }
}

/// A box past a `text-overflow` ellipsis is not painted.
#[test]
fn an_inline_block_pseudo_element_past_an_ellipsis_is_not_painted() {
    let png = render(
        "body { font-size: 10px; line-height: 10px } \
         div { width: 60px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis } \
         div::after { display: inline-block; content: \"x\"; width: 20px; height: 20px; \
         background: red; color: red }",
        "<div>AAAAAAAAAAAAAAAAAAAA</div>",
    );
    let (width, buffer) = pixels(&png);
    let red = buffer
        .chunks(4)
        .position(|p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    assert_eq!(red.map(|i| (i as u32 % width, i as u32 / width)), None);
}

/// A relatively positioned box with a negative `z-index` paints below the
/// text of its paragraph, also when the paragraph holds a translucent inline
/// element.
#[test]
fn an_inline_block_pseudo_element_with_a_negative_z_index_paints_below_the_text() {
    for body in [
        "<div><span class=s></span><span style=\"color:blue\">\u{2588}\u{2588}</span></div>",
        "<div><span class=s></span><span style=\"color:blue\">\u{2588}\u{2588}</span>\
         <span style=\"opacity:.5\">x</span></div>",
    ] {
        let png = render(
            "body { font-size: 10px; line-height: 10px } \
             .s::before { display: inline-block; content: \"x\"; position: relative; \
             z-index: -1; width: 40px; height: 10px; margin-right: -40px; background: red; \
             color: red }",
            body,
        );
        assert_eq!(pixel(&png, 5, 5), [0, 0, 255], "{body}");
        assert_eq!(pixel(&png, 35, 5), [255, 0, 0], "{body}");
    }
}

/// A translucent box composites over the translucent inline elements before
/// it, as the stacking context it is.
#[test]
fn a_translucent_inline_block_pseudo_element_composites_over_earlier_groups() {
    let png = render(
        "body { font-size: 10px; line-height: 10px } \
         span { opacity: .7; color: blue } \
         div::after { display: inline-block; content: \"x\"; width: 20px; height: 10px; \
         margin-left: -20px; background: red; color: red; opacity: .5 }",
        "<div><span>\u{2588}\u{2588}</span></div>",
    );
    let [r, g, b] = pixel(&png, 5, 5);
    assert!(
        (150..=180).contains(&r) && (115..=140).contains(&b),
        "{r} {g} {b}"
    );
}

/// A positioned box paints over positioned inline elements of lower stack
/// levels before it.
#[test]
fn a_positioned_inline_block_pseudo_element_paints_over_lower_stack_levels() {
    let png = render(
        "body { font-size: 10px; line-height: 10px } \
         span { position: relative; z-index: 1; color: blue } \
         div::after { display: inline-block; content: \"x\"; width: 20px; height: 10px; \
         margin-left: -20px; background: red; color: red; position: relative; z-index: 2 }",
        "<div><span>\u{2588}\u{2588}</span></div>",
    );
    assert_eq!(pixel(&png, 5, 5), [255, 0, 0]);
}
