//! Where a column end cuts a block of lines, alone, between borders or
//! padding, or inside wrappers, the clip of each piece hides the box's own
//! borders and padding at the cut, but not the ink of its glyphs, which shows
//! past the end of the column, as in Chromium.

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
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 128, 0];
const MAGENTA: [u8; 3] = [255, 0, 255];
const RED: [u8; 3] = [255, 0, 0];
const CYAN: [u8; 3] = [0, 255, 255];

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
/// 20px glyphs reach 4px above and below each line. The glyphs of the lines
/// are black, blue, green, magenta, cyan and black, in turn.
fn block(edges: &str, lines: usize) -> String {
    let lines = ["black", "blue", "green", "magenta", "cyan", "black"][..lines]
        .iter()
        .map(|color| format!("<span style=color:{color}>y</span>"))
        .collect::<Vec<_>>()
        .join("<br>");
    format!("<div style='line-height:12px;background:yellow;{edges}'>{lines}</div>")
}

#[test]
fn the_glyphs_of_a_bordered_block_show_past_the_column_end() {
    // Six lines between 4px borders fill two 40px columns. The glyph of the
    // third line reaches 4px past the end of the first column, where the
    // border below the block does not show, and the fourth line begins the
    // second column. Values match Chromium.
    let points = [(10, 42), (30, 42), (30, 38), (70, 1), (70, 37)];
    assert_eq!(
        pixels_at(
            &block("border-top:4px solid red;border-bottom:4px solid red", 6),
            &points
        ),
        [GREEN, WHITE, YELLOW, MAGENTA, BLACK]
    );
    // With padding above instead, the same.
    assert_eq!(
        pixels_at(&block("padding-top:4px", 6), &points[..4]),
        [GREEN, WHITE, YELLOW, MAGENTA]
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
        pixels_at(&body, &[(10, 47), (10, 50), (30, 47), (30, 50), (70, 1)]),
        [BLUE, BLUE, YELLOW, WHITE, GREEN]
    );
}

#[test]
fn the_glyphs_of_a_block_inside_wrappers_show_past_the_column_end() {
    // Six lines in a plain wrapper fill two 36px columns. The glyphs of the
    // last line of each column reach 4px past its end. Values match
    // Chromium.
    let points = [(10, 37), (30, 37), (70, 37), (70, 41)];
    assert_eq!(
        pixels_at(&format!("<div>{}</div>", block("", 6)), &points),
        [GREEN, WHITE, BLACK, WHITE]
    );
    // In a wrapper with 4px of padding above, the columns are 40px tall.
    assert_eq!(
        pixels_at(
            &format!("<div style='padding-top:4px'>{}</div>", block("", 6)),
            &[(10, 41), (30, 41), (70, 37), (70, 41)]
        ),
        [GREEN, WHITE, BLACK, WHITE]
    );
}

/// Six yellow lines 12px apart, with a magenta float 10px wide and `height`
/// tall at the right of line `line`, counted from zero.
fn block_with_float(line: usize, height: usize) -> String {
    let float = format!(
        "<span style='float:right;width:10px;height:{height}px;background:magenta'></span>"
    );
    let lines = ["black", "blue", "green", "magenta", "cyan", "black"]
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let float = if index == line { float.as_str() } else { "" };
            format!("{float}<span style=color:{color}>y</span>")
        })
        .collect::<Vec<_>>()
        .join("<br>");
    format!("<div style='line-height:12px;background:yellow'>{lines}</div>")
}

#[test]
fn a_float_of_a_line_goes_with_it_to_the_next_column() {
    // Six lines balance into two 36px columns. The float of the fourth line
    // goes with it to the top of the second column, at its right, beside
    // the line's magenta glyph, and the first column holds none of it.
    // Values match Chromium.
    let points = [(95, 1), (95, 28), (95, 32), (35, 20), (70, 1), (70, 40)];
    assert_eq!(
        pixels_at(&block_with_float(3, 30), &points),
        [MAGENTA, MAGENTA, YELLOW, YELLOW, MAGENTA, WHITE]
    );
    // In 40px columns that fill in turn, the same.
    assert_eq!(
        pixels_at(
            &format!(
                "<style>#c{{height:40px;column-fill:auto}}</style>{}",
                block_with_float(3, 30)
            ),
            &points[..5]
        ),
        [MAGENTA, MAGENTA, YELLOW, YELLOW, MAGENTA]
    );
}

#[test]
fn balanced_columns_grow_to_hold_a_tall_float() {
    // The 44px float of the fourth line would overflow the 36px columns
    // that the lines alone balance to, so the columns grow to 44px: the
    // first column holds four lines and the float ends with the second.
    // Values match Chromium.
    assert_eq!(
        pixels_at(
            &block_with_float(3, 44),
            &[(30, 42), (30, 45), (95, 43), (95, 45), (70, 1)]
        ),
        [YELLOW, WHITE, MAGENTA, WHITE, MAGENTA]
    );
}

#[test]
fn a_float_below_cloned_padding_grows_the_columns() {
    // With 4px of padding above the lines repeated in each column, the 38px
    // float of the fourth line starts 4px down the second column and reaches
    // 42px, so both columns grow to hold it. Values match Chromium.
    assert_eq!(
        pixels_at(
            &format!(
                "<style>#c>div{{padding-top:4px;box-decoration-break:clone}}</style>{}",
                block_with_float(3, 38)
            ),
            &[(30, 41), (95, 41), (95, 43), (70, 5)]
        ),
        [YELLOW, MAGENTA, WHITE, MAGENTA]
    );
}

#[test]
fn a_float_of_the_first_line_stays_in_the_first_column() {
    // The lines still break between the columns, and the float of the first
    // line stays beside it. Values match Chromium.
    assert_eq!(
        pixels_at(&block_with_float(0, 6), &[(35, 1), (35, 8), (95, 1)]),
        [MAGENTA, YELLOW, YELLOW]
    );
}

#[test]
fn a_float_holding_text_takes_its_text_to_the_next_column() {
    // The float of the fourth line holds two words of green 10px glyphs. It
    // goes with the line to the top of the second column, its text inside
    // it. Values match Chromium.
    let float = "<span style='float:right;width:20px;font:10px/10px Ahem;color:green;background:cyan'>ab cd</span>";
    let lines = ["black", "blue", "green", "magenta", "cyan", "black"]
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let float = if index == 3 { float } else { "" };
            format!("{float}<span style=color:{color}>y</span>")
        })
        .collect::<Vec<_>>()
        .join("<br>");
    assert_eq!(
        pixels_at(
            &format!("<div style='line-height:12px;background:yellow'>{lines}</div>"),
            &[(90, 1), (90, 18), (90, 22), (35, 20)]
        ),
        [GREEN, GREEN, YELLOW, YELLOW]
    );
}

#[test]
fn a_float_of_a_padded_paragraph_stays_beside_its_line() {
    // 12px of padding above the lines moves the float of the third line to
    // 36px, beside that line in the first column. Values match Chromium.
    let lines = ["black", "blue", "green", "magenta", "cyan", "black"]
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let float = if index == 2 {
                "<span style='float:right;width:10px;height:10px;background:red'></span>"
            } else {
                ""
            };
            format!("{float}<span style=color:{color}>y</span>")
        })
        .collect::<Vec<_>>()
        .join("<br>");
    assert_eq!(
        pixels_at(
            &format!(
                "<div style='line-height:12px;background:yellow;padding-top:12px'>{lines}</div>"
            ),
            &[(35, 37), (35, 47), (35, 30), (95, 1)]
        ),
        [RED, YELLOW, YELLOW, YELLOW]
    );
}

#[test]
fn a_float_moved_by_a_relative_inline_keeps_the_column_of_its_line() {
    // A relatively positioned inline moves the float of the third line 12px
    // down, past the end of the first column, but the float still belongs to
    // that line: the second column holds none of it. Values match Chromium.
    let float = "<span style='position:relative;top:12px'><span style='float:right;width:10px;height:6px;background:red'></span></span>";
    let lines = ["black", "blue", "green", "magenta", "cyan", "black"]
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let float = if index == 2 { float } else { "" };
            format!("{float}<span style=color:{color}>y</span>")
        })
        .collect::<Vec<_>>()
        .join("<br>");
    assert_eq!(
        pixels_at(
            &format!("<div style='line-height:12px;background:yellow'>{lines}</div>"),
            &[(95, 1), (95, 4), (35, 30)]
        ),
        [YELLOW, YELLOW, YELLOW]
    );
}

#[test]
fn a_flow_root_paragraph_keeps_the_height_of_its_float() {
    // A flow-root paragraph of one line holds a 50px float, so it is 50px
    // tall and fills the first column, and the next paragraph begins the
    // second column. Values match Chromium.
    let first = "<div style='line-height:12px;background:yellow;display:flow-root'>\
        <span style='float:right;width:10px;height:50px;background:magenta'></span>\
        <span style=color:black>y</span></div>";
    let rest = ["blue", "green", "magenta", "cyan", "black"]
        .iter()
        .map(|color| format!("<span style=color:{color}>y</span>"))
        .collect::<Vec<_>>()
        .join("<br>");
    assert_eq!(
        pixels_at(
            &format!("{first}<div style='line-height:12px;background:cyan'>{rest}</div>"),
            &[(70, 1), (35, 48), (90, 33), (70, 55)]
        ),
        [BLUE, MAGENTA, CYAN, BLACK]
    );
}
