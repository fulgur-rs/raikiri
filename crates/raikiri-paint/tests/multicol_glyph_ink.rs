//! Where a column end cuts a box with borders or padding, the clip of each
//! piece hides the borders and padding at the cut, but not the ink of the
//! glyphs inside, which shows past the end of the column, as in Chromium.

use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{
    FontCollectionBuilder, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults,
    RenderResources, layout, parse_html_with_resources,
};

const WIDTH: usize = 200;
const HEIGHT: usize = 100;
const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];
const YELLOW: [u8; 3] = [255, 255, 0];

/// Paint `body` in a 100px wide container of two columns 20px apart, with
/// 20px Ahem glyphs, and return the RGB pixel at each of `points`.
fn pixels_at(body: &str, points: &[(usize, usize)]) -> Vec<[u8; 3]> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:{WIDTH}px {HEIGHT}px;margin:0}}\
         body{{margin:0;background:white;font:20px/20px Ahem}}\
         #c{{width:100px;column-count:2;column-gap:20px;orphans:1;widows:1}}</style>\
         <div id=c>{body}</div>"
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
    let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        WIDTH as u32,
        HEIGHT as u32,
    );
    points
        .iter()
        .map(|&(x, y)| {
            let index = (y * WIDTH + x) * 4;
            [pixels[index], pixels[index + 1], pixels[index + 2]]
        })
        .collect()
}

/// A yellow block of `lines` lines 12px apart with the given edges, whose
/// 20px glyphs reach 4px above and below each line.
fn block(edges: &str, lines: usize) -> String {
    let lines = vec!["y"; lines].join("<br>");
    format!("<div style='line-height:12px;background:yellow;{edges}'>{lines}</div>")
}

#[test]
fn the_glyphs_of_a_bordered_block_show_past_the_column_end() {
    // Six lines between 4px borders fill two 40px columns. The glyph of the
    // last line of the first column reaches 4px past its end, where the
    // border below the block does not show. Values match Chromium.
    let points = [(10, 42), (30, 42), (30, 38), (70, 1)];
    assert_eq!(
        pixels_at(
            &block("border-top:4px solid red;border-bottom:4px solid red", 6),
            &points
        ),
        [BLACK, WHITE, YELLOW, BLACK]
    );
    // With padding above instead, the same.
    assert_eq!(
        pixels_at(&block("padding-top:4px", 6), &points[..2]),
        [BLACK, WHITE]
    );
}

#[test]
fn the_glyphs_of_a_bordered_block_among_lines_show_past_its_cut() {
    // Between two lines of the paragraph, a block of four lines between 4px
    // borders takes 24px of the first 48px column. The glyph of its second
    // line reaches 4px past the column end. Values match Chromium.
    let body = format!(
        "x{}x",
        block("border-top:4px solid red;border-bottom:4px solid red", 4)
    );
    assert_eq!(
        pixels_at(&body, &[(10, 47), (10, 50), (30, 47), (30, 50)]),
        [BLACK, BLACK, YELLOW, WHITE]
    );
}
