//! `::first-line` styles reach the text and the inline boxes of the first
//! formatted line (CSS Pseudo 4 section 2.1.2), with or without a
//! `::first-letter`.

use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{
    FontCollectionBuilder, LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults,
    RenderResources, layout, parse_html_with_resources,
};

const SIZE: u32 = 50;
const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// Rasterizes `body` in Ahem, where "X" fills its em square: a 10px line of
/// "X" is 100 pixels of its color.
fn raster(body: &str, css: &str) -> Vec<u8> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:{SIZE}px {SIZE}px;margin:0}}body{{margin:0;background:white;font:10px/10px Ahem}}p{{margin:0}}{css}</style>{body}"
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
    let page = result.page(0).unwrap();
    let (doc, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    raikiri_paint::paint_single_page_with_origin(&mut scene, doc, cascade, page_box, origin)
        .unwrap();
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        SIZE,
        SIZE,
    )
}

fn count(rgba: &[u8], color: [u8; 4]) -> usize {
    rgba.chunks_exact(4).filter(|pixel| *pixel == color).count()
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIZE + x) * 4) as usize;
    rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn the_first_line_takes_the_color_without_a_first_letter() {
    let rgba = raster("<p>X</p>", "p::first-line{color:blue}");
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, BLACK), 0);
}

#[test]
fn only_the_first_formatted_line_takes_it() {
    let rgba = raster("<p>X<br>X</p>", "p{color:red} p::first-line{color:blue}");
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, RED), 100);
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_wrapped_paragraph_styles_its_first_wrapped_line() {
    let rgba = raster(
        "<p>XX XX</p>",
        "p{width:20px;color:red} p::first-line{color:blue}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, RED), 200);
}

#[test]
fn inline_elements_inherit_it_unless_they_set_their_own() {
    let rgba = raster(
        "<p>A<span>B</span><span class=own>C</span><br>D<span>E</span></p>",
        "p{color:red} p::first-line{color:blue} .own{color:green}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, GREEN), 100);
    assert_eq!(count(&rgba, RED), 200);
}

#[test]
fn an_inline_element_split_over_lines_has_the_style_on_its_first_line_only() {
    let rgba = raster(
        "<p><span>A<br>B</span></p>",
        "p{color:red} p::first-line{color:blue}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn borders_in_currentcolor_use_the_first_line_color_on_the_first_line() {
    // The borders of the two pieces of the `span`: its start edge on the
    // first line, its end edge on the second.
    let rgba = raster(
        "<p>A<span>B<br>C</span></p>",
        "p{color:red} p::first-line{color:blue} span{border:1px solid currentColor}",
    );
    assert_eq!(pixel(&rgba, 10, 5), BLUE, "left border of the first piece");
    assert_eq!(pixel(&rgba, 15, 0), BLUE, "top border of the first piece");
    assert_eq!(
        pixel(&rgba, 10, 15),
        RED,
        "right border of the second piece"
    );
    assert_eq!(
        pixel(&rgba, 5, 20),
        RED,
        "bottom border of the second piece"
    );
}

#[test]
fn the_first_line_font_size_changes_the_line() {
    let rgba = raster(
        "<p>X<br>X</p>",
        "p{line-height:normal;color:red} p::first-line{font-size:20px;color:blue}",
    );
    assert_eq!(count(&rgba, BLUE), 400);
    assert_eq!(count(&rgba, RED), 100);
    assert_eq!(pixel(&rgba, 15, 15), BLUE);
    assert_eq!(pixel(&rgba, 5, 25), RED);
}

#[test]
fn a_first_letter_inherits_the_first_line_color() {
    let rgba = raster(
        "<p>XX<br>X</p>",
        "p{color:red} p::first-line{color:blue} p::first-letter{font-size:10px}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, RED), 100);
}

#[test]
fn a_block_around_the_paragraph_gives_its_first_line_over_the_blocks_between() {
    // The inner blocks have a `color` of their own, which is not the color
    // of the first line they are on.
    let rgba = raster(
        "<div class=outer><div class=mid><p>X<br>X</p></div></div>",
        ".outer::first-line{color:green} .mid{color:blue} p{color:red}",
    );
    assert_eq!(pixel(&rgba, 5, 5), GREEN);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn generated_content_on_the_first_line_inherits_it() {
    let rgba = raster(
        "<p>A</p>",
        "p{color:red} p::first-line{color:blue} p::before{content:'B'} p::after{content:'C';color:green}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, GREEN), 100);
    assert_eq!(count(&rgba, RED), 0);
}

#[test]
fn a_nested_block_holds_the_first_line_of_its_container() {
    // The first formatted line of `.outer` is the first line of the block
    // inside it; the text after the block is on a later line.
    let rgba = raster(
        "<div class=outer><div>X</div>X</div>",
        ".outer{color:red} .outer::first-line{color:blue}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_block_holds_the_first_line_past_boxes_that_take_no_room() {
    // A comment, a script, hidden, out-of-flow and floated boxes, collapsible
    // white space and a `display: contents` wrapper come before the block.
    let rgba = raster(
        "<div class=outer> <!--c--><script>0</script><span style='display:none'>N</span>\
         <span style='position:absolute'></span><span style='float:left;width:0;height:0'></span>\
         <span style='display:contents'><div>X</div></span>X</div>",
        ".outer{color:red} .outer::first-line{color:blue}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_line_break_first_leaves_the_first_line_empty() {
    let rgba = raster("<p><br>X</p>", "p{color:red} p::first-line{color:blue}");
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn an_atomic_inline_first_keeps_the_text_beside_it_on_the_first_line() {
    let rgba = raster(
        "<p><span class=box></span>X</p>",
        "p{color:red} p::first-line{color:blue} .box{display:inline-block;width:5px;height:5px}",
    );
    assert_eq!(pixel(&rgba, 10, 5), BLUE);
}

#[test]
fn a_paragraph_of_boxes_that_take_no_room_draws_nothing() {
    let rgba = raster(
        "<div class=outer> <span style='float:left;width:0;height:0'></span>\
         <span style='position:absolute'></span><span></span> </div>",
        ".outer{color:red} .outer::first-line{color:blue}",
    );
    assert_eq!(count(&rgba, BLUE) + count(&rgba, RED), 0);
}

#[test]
fn an_empty_inline_box_is_on_the_first_line() {
    // A paragraph whose only content is the border of an empty inline box.
    let rgba = raster(
        "<p><span class=e></span></p>",
        "p{color:red} p::first-line{color:blue} .e{border-left:5px solid currentColor}",
    );
    assert_eq!(pixel(&rgba, 2, 5), BLUE);
    assert_eq!(count(&rgba, RED), 0);
}

#[test]
fn preserved_white_space_is_content_on_the_first_line() {
    // Unlike collapsible white space, the preserved space before the block
    // forms a line of the paragraph, so the block is not on the first line.
    let rgba = raster(
        "<div class=outer> <div>X</div></div>",
        ".outer{white-space:pre;color:red} .outer::first-line{color:blue}",
    );
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn white_space_that_is_discarded_does_not_hold_the_first_line() {
    let rgba = raster(
        "<div class=outer> <div>X</div></div>",
        ".outer{white-space-collapse:discard;color:red} .outer::first-line{color:blue} \
         .outer div{white-space-collapse:collapse}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
}

#[test]
fn a_block_before_pseudo_holds_the_first_line_away_from_the_text() {
    // The line of the block `::before` is the first formatted line, so the
    // paragraph's own text is on a later one.
    let rgba = raster(
        "<p>X</p>",
        "p{color:red} p::first-line{color:blue} p::before{content:'';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(count(&rgba, RED), 100);
}

#[test]
fn a_block_before_with_text_takes_the_first_line_and_the_text_does_not() {
    // The first formatted line is the `::before` box's first line, so only
    // its two glyphs take the color; the four of the text are on a later one.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'XX';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, RED), 400);
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_block_before_keeps_its_own_box_under_the_first_line() {
    // Only the text of the box is on the `::first-line`, not the box itself:
    // its background still shows around the glyphs.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'XX';display:block;background:rgb(0,128,0)}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, GREEN), 200);
    assert_eq!(pixel(&rgba, 30, 5), GREEN);
}

#[test]
fn the_first_line_background_is_drawn_over_the_text_of_a_block_before() {
    // Over the glyphs of the box's first line, not its full width: the box's
    // own background shows around them, and the text after it has none.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{background:blue;color:transparent} \
         p::before{content:'XX';display:block;background:rgb(0,128,0)}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 25, 5), GREEN);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn the_first_line_color_wins_over_the_own_color_of_a_block_before() {
    // The `::first-line` box sits inside the block, so its declaration
    // reaches the text before the block's own.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'XX';display:block;color:rgb(0,128,0)}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, GREEN), 0);
}

#[test]
fn a_block_before_keeps_the_values_the_first_line_does_not_set() {
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'X';display:block;font-size:20px;line-height:20px}",
    );
    assert_eq!(count(&rgba, BLUE), 400);
    assert_eq!(pixel(&rgba, 15, 15), BLUE);
    assert_eq!(pixel(&rgba, 5, 25), RED);
}

#[test]
fn only_the_first_line_of_a_block_before_takes_the_first_line() {
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'XX XX';display:block;width:20px}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_block_before_of_a_counter_takes_the_first_line() {
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px;counter-reset:a} p::first-line{color:blue} \
         p::before{content:counter(a);display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn a_block_before_of_preserved_white_space_holds_the_first_line() {
    // The preserved space makes a line, though nothing of it shows.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:' ';display:block;white-space:pre}",
    );
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn a_block_before_of_collapsing_white_space_makes_no_line() {
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:' ';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn a_block_before_whose_resolved_content_collapses_makes_no_line() {
    // The content is known only when the paragraph is laid out. With no line
    // in the box nothing is on the `::first-line`: not the text of the
    // paragraph, and neither a background nor an underline.
    for body in [
        "<p>X X</p>",
        "<p data-prefix=''>X X</p>",
        "<p data-prefix='  '>X X</p>",
    ] {
        let rgba = raster(
            body,
            "p{color:red;width:40px} \
             p::first-line{background:blue;text-decoration:underline blue;text-underline-offset:12px} \
             p::before{content:attr(data-prefix);display:block}",
        );
        assert_eq!(count(&rgba, BLUE), 0, "{body}");
        assert!(tinted_rows(&rgba, 2).is_empty(), "{body}");
        assert_eq!(count(&rgba, RED), 200, "{body}");
    }
}

#[test]
fn a_block_before_whose_resolved_content_is_preserved_white_space_holds_the_first_line() {
    // The preserved space makes a line, and the background covers its advance.
    let rgba = raster(
        "<p data-prefix=' '>XX</p>",
        "p{color:red;width:40px} p::first-line{background:blue} \
         p::before{content:attr(data-prefix);display:block;white-space:pre}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, RED), 200);
}

#[test]
fn the_first_line_of_an_enclosing_block_reaches_a_block_before() {
    let rgba = raster(
        "<div><p>XXXX</p></div>",
        "p{color:red;width:40px} div::first-line{color:blue} \
         p::before{content:'XX';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn a_block_after_takes_the_first_line_of_an_empty_paragraph() {
    let rgba = raster(
        "<p></p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::after{content:'XX';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 200);
    assert_eq!(count(&rgba, RED), 0);
}

#[test]
fn a_block_after_does_not_take_the_first_line_after_text() {
    let rgba = raster(
        "<p>X</p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::after{content:'XX';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, RED), 200);
    assert_eq!(pixel(&rgba, 5, 15), RED);
}

#[test]
fn a_block_before_of_an_inline_element_is_not_the_first_line() {
    // A block inside an inline keeps the first formatted line from the
    // paragraph, which has none of its own to style.
    let rgba = raster(
        "<p><span>XX</span></p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         span::before{content:'XX';display:block}",
    );
    assert_eq!(count(&rgba, BLUE), 0);
    assert_eq!(count(&rgba, RED), 400);
}

/// The rows that hold a pixel `tint` is the strongest channel of, which is how
/// a thin line shows once it is anti-aliased.
fn tinted_rows(rgba: &[u8], tint: usize) -> Vec<usize> {
    let mut rows: Vec<usize> = rgba
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, px)| (0..3).all(|channel| channel == tint || px[tint] > px[channel]))
        .map(|(at, _)| at / SIZE as usize)
        .collect();
    rows.dedup();
    rows
}

#[test]
fn the_content_after_a_block_before_keeps_its_own_values() {
    // Neither the content of the paragraph nor the boxes generated after the
    // `::before` take the `::first-line`: they are on later lines.
    let rgba = raster(
        "<p><span>XX</span></p>",
        "p{color:red;width:40px} p::first-line{color:blue} \
         p::before{content:'X';display:block} span::before{content:'X';display:block} \
         span::after{content:'X'}",
    );
    assert_eq!(count(&rgba, BLUE), 100);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn the_first_line_decoration_reaches_the_text_of_a_block_before() {
    // A line-through is drawn over the text of the line it belongs to, so it
    // shows on the first line rather than under the text after it.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{text-decoration:line-through blue} \
         p::before{content:'X';display:block}",
    );
    let rows = tinted_rows(&rgba, 2);
    assert!(!rows.is_empty(), "the first line is struck through");
    assert!(
        rows.iter().all(|&y| y < 10),
        "only the first line is struck through: {rows:?}"
    );
}

#[test]
fn the_first_line_background_in_currentcolor_takes_the_color_of_a_block_before() {
    // The `::first-line` box sits inside the block, so `currentColor` is the
    // green of the block and not the red of the paragraph. The space between
    // the glyphs has no ink, so only the background shows there.
    let rgba = raster(
        "<p>XXXX</p>",
        "p{color:red;width:40px} p::first-line{background:currentColor} \
         p::before{content:'X X';display:block;color:rgb(0,128,0)}",
    );
    assert_eq!(pixel(&rgba, 15, 5), GREEN);
    assert_eq!(count(&rgba, RED), 400);
}

#[test]
fn the_first_line_decoration_in_currentcolor_takes_the_color_of_a_block_before() {
    // The underline lies 12px below the baseline of the `::before` line, past
    // its glyphs. Its default color is the green of the block, not the red of
    // the paragraph.
    let rgba = raster(
        "<p></p>",
        "p{color:red} p::first-line{text-decoration:underline;text-underline-offset:12px} \
         p::before{content:'X';display:block;color:rgb(0,128,0)}",
    );
    let green = tinted_rows(&rgba, 1);
    assert!(
        green.iter().any(|&y| (19..24).contains(&y)),
        "the line is underlined in green: {green:?}"
    );
    assert!(tinted_rows(&rgba, 0).is_empty(), "no red is drawn");
}

#[test]
fn a_decoration_of_an_outer_first_line_does_not_reach_a_block_before() {
    // The `::first-line` of the paragraph is the one inside the block; the one
    // of the `div` around it does not reach the line.
    let rgba = raster(
        "<div><p></p></div>",
        "div::first-line{text-decoration:underline blue;text-underline-offset:12px} \
         p{color:red} p::first-line{background:rgb(0,128,0)} \
         p::before{content:'X';display:block}",
    );
    assert!(tinted_rows(&rgba, 2).is_empty(), "no underline is drawn");
}

#[test]
fn a_decoration_on_the_first_line_of_the_block_itself_is_drawn() {
    // The underline sits 12px below the baseline of its line, so below the
    // first line when it is drawn on that line and below the second when it
    // is drawn on both.
    let rgba = raster(
        "<p>X<br>X</p>",
        "p{color:red} p::first-line{text-decoration:underline green;text-underline-offset:12px}",
    );
    let rows = tinted_rows(&rgba, 1);
    assert!(!rows.is_empty(), "the first line is underlined");
    assert!(
        rows.iter().all(|&y| (19..24).contains(&y)),
        "only the first line is underlined: {rows:?}"
    );
}

#[test]
fn a_decoration_of_the_block_and_one_of_its_first_line_both_reach_the_first_line() {
    let rgba = raster(
        "<p>X<br>X</p>",
        "p{color:red;text-decoration:underline blue;text-underline-offset:12px} \
         p::first-line{text-decoration:underline green}",
    );
    let green = tinted_rows(&rgba, 1);
    let blue = tinted_rows(&rgba, 2);
    assert!(green.iter().all(|&y| (19..24).contains(&y)), "{green:?}");
    assert!(!green.is_empty(), "the first line has the green underline");
    assert!(
        blue.iter().any(|&y| (29..34).contains(&y)),
        "the second line keeps the block's underline: {blue:?}"
    );
}

#[test]
fn a_decoration_of_a_nested_first_line_takes_the_color_of_the_first_line_around_it() {
    // The underline of `.inner::first-line` is in `currentColor`, which is
    // the blue of the `::first-line` of the block around it, not the red of
    // `.inner` itself. It lies 20px below the baseline of the first line.
    let rgba = raster(
        "<div class=outer><div class=inner>X<br>X</div></div>",
        ".outer::first-line{color:blue} \
         .inner{color:red} \
         .inner::first-line{text-decoration:underline;text-underline-offset:20px}",
    );
    let blue = tinted_rows(&rgba, 2);
    let red = tinted_rows(&rgba, 0);
    assert!(blue.iter().any(|&y| (27..32).contains(&y)), "{blue:?}");
    assert!(red.iter().all(|&y| y < 27), "{red:?}");
}

#[test]
fn the_first_line_box_takes_in_a_comparison_margin_at_the_paragraph_width() {
    // `max(1px, 25%)` is 10px in the 40px paragraph: the first-line box runs
    // from the margin edge of the span at x = 0, so its background shows
    // left of the glyph.
    let rgba = raster(
        r#"<p style="width:40px"><span style="margin-left:max(1px, 25%)">X</span></p>"#,
        "p::first-line{background:blue}",
    );
    assert_eq!(pixel(&rgba, 5, 5), BLUE);
    assert_eq!(pixel(&rgba, 15, 5), BLACK);
}
