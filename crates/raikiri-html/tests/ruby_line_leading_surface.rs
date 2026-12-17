//! How lines make room for their ruby annotations. A line grows by as much
//! of an annotation as reaches past its leading, and consecutive lines share
//! the leading around their annotations: an annotation that reaches past one
//! line's edge takes the leading the neighbouring line leaves on that side.
//! The expected boxes are Chromium's, with Ahem glyphs of 10px or 20px.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The box `(x, y, width, height)` of every element with an id in `body`,
/// sorted by id.
fn boxes(body: &str) -> Vec<(String, [f32; 4])> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:800px 600px;margin:0}} \
         body{{margin:0;font:10px/10px Ahem}}</style>{body}"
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
    let page = result.pages().next().unwrap();
    let dom = page.dom();
    let mut boxes: Vec<_> = page
        .fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), [rect.x, rect.y, rect.width, rect.height]))
        })
        .collect();
    boxes.sort_by(|a, b| a.0.cmp(&b.0));
    boxes
}

fn assert_boxes(body: &str, expected: &[(&str, [f32; 4])]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|&(id, rect)| (id.to_owned(), rect))
        .collect();
    assert_eq!(boxes(body), expected, "{body}");
}

#[test]
fn an_annotation_over_a_line_takes_the_leading_under_the_line_before() {
    assert_boxes(
        "<p id=p style='margin:0;font:10px/30px Ahem'>a<br><ruby style='font-size:20px'>\
         <rb id=b>XX</rb><rt id=r>YY</rt></ruby></p>",
        &[
            ("b", [0.0, 35.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 63.0]),
            ("r", [0.0, 25.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn an_annotation_under_a_line_takes_the_leading_over_the_line_after() {
    assert_boxes(
        "<p id=p style='margin:0;font:10px/30px Ahem'><ruby style='font-size:20px;\
         ruby-position:under'><rb id=b>XX</rb><rt id=r>YY</rt></ruby><br>a</p>",
        &[
            ("b", [0.0, 5.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 63.0]),
            ("r", [0.0, 25.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn lines_annotated_over_each_share_the_leading_between_them() {
    assert_boxes(
        "<p id=p style='margin:0;font:20px/30px Ahem'><ruby><rb id=b1>XX</rb><rt id=r1>YY</rt>\
         </ruby><br><ruby><rb id=b2>XX</rb><rt id=r2>YY</rt></ruby></p>",
        &[
            ("b1", [0.0, 10.0, 40.0, 20.0]),
            ("b2", [0.0, 40.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 65.0]),
            ("r1", [0.0, 0.0, 40.0, 10.0]),
            ("r2", [0.0, 30.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn annotations_facing_each_other_share_no_leading() {
    // The first line's annotation is under it and the second's over it:
    // neither line has leading left on the side the other one reaches.
    let body = |line_height| {
        format!(
            "<p id=p style='margin:0;font:20px/{line_height}px Ahem'><ruby style=\
             'ruby-position:under'><rb id=b1>XX</rb><rt id=r1>YY</rt></ruby><br><ruby>\
             <rb id=b2>XX</rb><rt id=r2>YY</rt></ruby></p>"
        )
    };
    assert_boxes(
        &body(30),
        &[
            ("b1", [0.0, 5.0, 40.0, 20.0]),
            ("b2", [0.0, 45.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 70.0]),
            ("r1", [0.0, 25.0, 40.0, 10.0]),
            ("r2", [0.0, 35.0, 40.0, 10.0]),
        ],
    );
    assert_boxes(
        &body(60),
        &[
            ("b1", [0.0, 20.0, 40.0, 20.0]),
            ("b2", [0.0, 80.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 120.0]),
            ("r1", [0.0, 40.0, 40.0, 10.0]),
            ("r2", [0.0, 70.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn only_the_line_right_before_lends_its_leading() {
    assert_boxes(
        "<p id=p style='margin:0;font:10px/20px Ahem'>a<br><ruby style='font-size:20px'>\
         <rb id=b>XX</rb><rt id=r>YY</rt></ruby><br>c</p>",
        &[
            ("b", [0.0, 25.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 800.0, 68.0]),
            ("r", [0.0, 15.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn a_wrapped_line_shares_the_leading_of_the_line_it_wraps_from() {
    assert_boxes(
        "<p id=p style='margin:0;font:10px/30px Ahem;width:40px'><span style='font-size:20px'>\
         XX <ruby><rb id=b>XX</rb><rt id=r>YY</rt></ruby></span></p>",
        &[
            ("b", [0.0, 38.0, 40.0, 20.0]),
            ("p", [0.0, 0.0, 40.0, 66.0]),
            ("r", [0.0, 28.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn a_list_item_shares_the_leading_of_its_lines() {
    assert_boxes(
        "<ul style='margin:0;padding:0 0 0 40px;font:10px/30px Ahem'><li id=li>a<br><ruby \
         style='font-size:20px'><rb id=b>XX</rb><rt id=r>YY</rt></ruby></li></ul>",
        &[
            ("b", [40.0, 35.0, 40.0, 20.0]),
            ("li", [40.0, 0.0, 760.0, 63.0]),
            ("r", [40.0, 25.0, 40.0, 10.0]),
        ],
    );
}

#[test]
fn vertical_lines_share_the_leading_on_the_side_of_their_annotations() {
    let body = |mode| {
        format!(
            "<div id=d style='writing-mode:{mode};height:200px;font:20px/30px Ahem'><ruby>\
             <rb id=b1>XX</rb><rt id=r1>YY</rt></ruby><br><ruby><rb id=b2>XX</rb>\
             <rt id=r2>YY</rt></ruby></div>"
        )
    };
    assert_boxes(
        &body("vertical-lr"),
        &[
            ("b1", [5.0, 0.0, 20.0, 40.0]),
            ("b2", [35.0, 0.0, 20.0, 40.0]),
            ("d", [0.0, 0.0, 65.0, 200.0]),
            ("r1", [25.0, 0.0, 10.0, 40.0]),
            ("r2", [55.0, 0.0, 10.0, 40.0]),
        ],
    );
    assert_boxes(
        &body("vertical-rl"),
        &[
            ("b1", [35.0, 0.0, 20.0, 40.0]),
            ("b2", [5.0, 0.0, 20.0, 40.0]),
            ("d", [0.0, 0.0, 65.0, 200.0]),
            ("r1", [55.0, 0.0, 10.0, 40.0]),
            ("r2", [25.0, 0.0, 10.0, 40.0]),
        ],
    );
}

#[test]
fn a_larger_ruby_grows_its_line_by_the_annotation_past_the_leading() {
    // The 10px annotation over the 20px base reaches 5px past the 30px line:
    // the line grows by that much, and the next line's 5px annotation fits
    // in the leading under the first line.
    assert_boxes(
        "<p id=p style='margin:0;font:10px/30px Ahem'><ruby style='font-size:20px'>\
         <rb id=b1>XX</rb><rt id=r1>YY</rt></ruby><span style='font-size:20px'>Z</span><br>\
         <ruby><rb id=b2>QQ</rb><rt id=r2>RR</rt></ruby></p>",
        &[
            ("b1", [0.0, 10.0, 40.0, 20.0]),
            ("b2", [0.0, 48.0, 20.0, 10.0]),
            ("p", [0.0, 0.0, 800.0, 68.0]),
            ("r1", [0.0, 0.0, 40.0, 10.0]),
            ("r2", [0.0, 43.0, 20.0, 5.0]),
        ],
    );
}

#[test]
fn boxes_stacked_in_a_ruby_keep_the_annotation_strut_under_the_box() {
    // As in Chromium, the inline-block of the annotation sits on the
    // baseline of the annotation's line, whose strut adds 2px of descent
    // below it.
    assert_boxes(
        "<div id=w style='width:100px'><ruby><rb><span id=b style='display:inline-block;\
         width:100px;height:50px'></span></rb><rt><span id=r style='display:inline-block;\
         width:100px;height:50px'></span></rt></ruby></div>",
        &[
            ("b", [0.0, 50.0, 100.0, 50.0]),
            ("r", [0.0, 0.0, 100.0, 50.0]),
            ("w", [0.0, 0.0, 100.0, 102.0]),
        ],
    );
}

/// The page and glyph top of every glyph of text in `body` on pages 200px
/// wide and 100px tall.
fn glyph_tops(body: &str) -> Vec<(u32, char, i32)> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}} body{{margin:0}}</style>{body}"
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
    let mut glyphs = Vec::new();
    for index in 0..result.page_count() {
        let page = result.page(index).unwrap();
        for run in page.text_runs().into_iter().filter(|run| run.owns_text) {
            for glyph in run.text.chars().filter(|glyph| !glyph.is_whitespace()) {
                glyphs.push((index, glyph, (run.origin.1 - run.ascent).round() as i32));
            }
        }
    }
    glyphs.sort_unstable();
    glyphs
}

#[test]
fn a_line_moved_to_the_next_page_starts_at_its_top() {
    // The fourth line would take 5px of the leading under the third, which
    // still leaves it crossing the page end: on the next page it starts at
    // the top with its annotation.
    assert_eq!(
        glyph_tops(
            "<p style='margin:0;font:10px/30px Ahem;orphans:1;widows:1'>a<br>a<br>a<br>\
             <ruby style='font-size:20px'><rb>X</rb><rt>Y</rt></ruby></p>"
        ),
        [
            (0, 'a', 10),
            (0, 'a', 40),
            (0, 'a', 70),
            (1, 'X', 10),
            (1, 'Y', 0)
        ]
    );
}

#[test]
fn a_float_on_a_line_that_shares_leading_starts_where_the_line_before_ends() {
    assert_boxes(
        "<p id=p style='margin:0;font:10px/30px Ahem;width:100px'>a<br><span id=f \
         style='float:left;width:50px;height:10px'></span><ruby style='font-size:20px'>\
         <rb id=b>XX</rb><rt id=r>YY</rt></ruby></p>",
        &[
            ("b", [50.0, 35.0, 40.0, 20.0]),
            ("f", [0.0, 30.0, 50.0, 10.0]),
            ("p", [0.0, 0.0, 100.0, 63.0]),
            ("r", [50.0, 25.0, 40.0, 10.0]),
        ],
    );
}
