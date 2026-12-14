//! Columns with a height of their own (`column-height`) and columns that wrap
//! into rows (`column-wrap`), CSS Multi-column Layout 2, section 3.
//!
//! The expected pieces are the ones Chromium gives the same markup in an 800px
//! by 600px viewport with the body margin of 8px and 10px Ahem text: each is
//! the left, top, width and height of a client rectangle of the element.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// One piece of a box: its left, top, width and height.
type Piece = (f32, f32, f32, f32);

/// The pieces of each element with an `id` on the only page.
fn pieces_of(body: &str) -> Vec<(String, Piece)> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }} div {{ box-sizing: border-box }}</style>{body}"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    let page = result.page(0).expect("page");
    let dom = page.dom();
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), (rect.x, rect.y, rect.width, rect.height)))
        })
        .collect()
}

/// Lays out `body` and checks the pieces of each element in `expected`,
/// all of them and in order.
fn check(label: &str, body: &str, expected: &[(&str, &[Piece])]) {
    let pieces = pieces_of(body);
    for &(id, rects) in expected {
        let got: Vec<Piece> = pieces
            .iter()
            .filter(|(name, _)| name == id)
            .map(|(_, rect)| *rect)
            .collect();
        assert!(
            got.len() == rects.len()
                && got.iter().zip(rects).all(|(got, rect)| {
                    (got.0 - rect.0).abs() <= 0.05
                        && (got.1 - rect.1).abs() <= 0.05
                        && (got.2 - rect.2).abs() <= 0.05
                        && (got.3 - rect.3).abs() <= 0.05
                }),
            "{label}: #{id} has pieces {got:?}, expected {rects:?}"
        );
    }
}

/// The block after the container, 5px tall, at `top`.
fn after(top: f32) -> (&'static str, &'static [Piece]) {
    let piece: &'static [Piece] = Box::leak(Box::new([(8.0, top, 784.0, 5.0)]));
    ("after", piece)
}

const AFTER: &str = "<div id=after style='height:5px'></div>";

/// Two columns 100px wide with no column gap.
const TWO: &str = "columns:2;width:200px;column-gap:0";

#[test]
fn columns_with_a_height_wrap_into_rows() {
    let rows: &[Piece] = &[
        (8.0, 8.0, 100.0, 20.0),
        (108.0, 8.0, 100.0, 20.0),
        (8.0, 38.0, 100.0, 20.0),
        (108.0, 38.0, 100.0, 20.0),
        (8.0, 68.0, 100.0, 10.0),
        (108.0, 68.0, 100.0, 10.0),
    ];
    for style in [
        format!("{TWO};column-height:20px;row-gap:10px"),
        "columns:2 / 20px;width:200px;column-gap:0;row-gap:10px".to_owned(),
    ] {
        check(
            &style,
            &format!("<div style='{style}'><div id=a style='height:100px'></div></div>{AFTER}"),
            &[("a", rows), after(88.0)],
        );
    }
}

#[test]
fn the_lines_of_a_paragraph_wrap_into_rows() {
    let spans = (0..7)
        .map(|index| format!("<span id=l{index}>x</span>"))
        .collect::<Vec<_>>()
        .join("<br>");
    let line = |x: f32, y: f32| -> &'static [Piece] { Box::leak(Box::new([(x, y, 10.0, 10.0)])) };
    check(
        "lines",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:5px'><p id=p style='margin:0'>{spans}</p></div>{AFTER}"
        ),
        &[
            ("l0", line(8.0, 8.0)),
            ("l1", line(8.0, 18.0)),
            ("l2", line(108.0, 8.0)),
            ("l3", line(108.0, 18.0)),
            ("l4", line(8.0, 33.0)),
            ("l5", line(8.0, 43.0)),
            ("l6", line(108.0, 33.0)),
            after(53.0),
        ],
    );
}

#[test]
fn spanners_in_a_wrapper_take_room_from_their_rows() {
    check(
        "spanner",
        &format!(
            "<div style='{TWO};column-height:20px;column-wrap:wrap;row-gap:10px'><div id=w>\
             <div id=a style='height:10px'></div>\
             <div id=s style='column-span:all;height:5px'></div>\
             <div id=b style='height:30px'></div>\
             <div id=t style='column-span:all;height:15px'></div>\
             <div id=u style='column-span:all;height:15px'></div>\
             <div id=c style='height:30px'></div></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 100.0, 5.0), (108.0, 8.0, 100.0, 5.0)]),
            ("s", &[(8.0, 13.0, 200.0, 5.0)]),
            (
                "b",
                &[
                    (8.0, 18.0, 100.0, 10.0),
                    (108.0, 18.0, 100.0, 10.0),
                    (8.0, 38.0, 100.0, 5.0),
                    (108.0, 38.0, 100.0, 5.0),
                ],
            ),
            ("t", &[(8.0, 43.0, 200.0, 15.0)]),
            ("u", &[(8.0, 68.0, 200.0, 15.0)]),
            (
                "c",
                &[
                    (8.0, 83.0, 100.0, 5.0),
                    (108.0, 83.0, 100.0, 5.0),
                    (8.0, 98.0, 100.0, 10.0),
                    (108.0, 98.0, 100.0, 10.0),
                ],
            ),
            after(118.0),
        ],
    );
}

#[test]
fn columns_that_do_not_wrap_overflow_their_row() {
    check(
        "nowrap",
        &format!(
            "<div style='{TWO};column-height:20px;column-wrap:nowrap'><div id=a style='height:70px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 20.0),
                    (108.0, 8.0, 100.0, 20.0),
                    (208.0, 8.0, 100.0, 20.0),
                    (308.0, 8.0, 100.0, 10.0),
                ],
            ),
            after(28.0),
        ],
    );
}

#[test]
fn wrapping_rows_without_a_column_height_take_the_container_height() {
    check(
        "height",
        &format!(
            "<div style='{TWO};height:30px;column-wrap:wrap;row-gap:10px'><div id=a style='height:100px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 30.0),
                    (108.0, 8.0, 100.0, 30.0),
                    (8.0, 48.0, 100.0, 20.0),
                    (108.0, 48.0, 100.0, 20.0),
                ],
            ),
            after(38.0),
        ],
    );
}

#[test]
fn without_any_height_forced_breaks_fill_the_rows() {
    check(
        "forced",
        &format!(
            "<div style='{TWO};column-wrap:wrap;row-gap:10px'>\
             <div id=a style='height:10px;break-after:column'></div>\
             <div id=b style='height:30px;break-after:column'></div>\
             <div id=c style='height:20px'></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 100.0, 10.0)]),
            ("b", &[(108.0, 8.0, 100.0, 30.0)]),
            ("c", &[(8.0, 48.0, 100.0, 10.0), (108.0, 48.0, 100.0, 10.0)]),
            after(58.0),
        ],
    );
}

#[test]
fn right_to_left_rows_start_at_the_right() {
    check(
        "rtl",
        &format!(
            "<div style='columns:2;width:200px;column-gap:20px;column-height:20px;row-gap:10px;direction:rtl'>\
             <div id=a style='height:60px'></div>\
             <div id=m style='width:40px;height:10px;margin:0 auto'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (118.0, 8.0, 90.0, 20.0),
                    (8.0, 8.0, 90.0, 20.0),
                    (118.0, 38.0, 90.0, 15.0),
                    (8.0, 38.0, 90.0, 5.0),
                ],
            ),
            ("m", &[(33.0, 43.0, 40.0, 10.0)]),
            after(58.0),
        ],
    );
}

#[test]
fn a_minimum_height_and_insets_size_the_container() {
    check(
        "minheight",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px;min-height:90px;padding:3px;border:2px solid'>\
             <div id=a style='height:30px'></div></div>{AFTER}"
        ),
        &[
            ("a", &[(13.0, 13.0, 95.0, 15.0), (108.0, 13.0, 95.0, 15.0)]),
            after(98.0),
        ],
    );
}

#[test]
fn the_normal_row_gap_of_columns_is_one_em() {
    check(
        "normal gap",
        &format!(
            "<div style='{TWO};column-height:20px'><div id=a style='height:70px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 20.0),
                    (108.0, 8.0, 100.0, 20.0),
                    (8.0, 38.0, 100.0, 15.0),
                    (108.0, 38.0, 100.0, 15.0),
                ],
            ),
            after(58.0),
        ],
    );
}

#[test]
fn a_box_with_size_containment_is_not_broken() {
    check(
        "contained",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px;column-fill:auto'>\
             <div id=a style='height:10px'></div>\
             <div id=b style='height:15px;contain:size'></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 100.0, 10.0)]),
            ("b", &[(108.0, 8.0, 100.0, 15.0)]),
            after(28.0),
        ],
    );
}

#[test]
fn rows_overflow_a_container_that_a_maximum_height_holds_shorter() {
    check(
        "max-height",
        &format!(
            "<div id=m style='{TWO};column-height:20px;row-gap:10px;max-height:40px'><div id=a style='height:100px'></div></div>{AFTER}"
        ),
        &[
            ("m", &[(8.0, 8.0, 200.0, 40.0)]),
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 20.0),
                    (108.0, 8.0, 100.0, 20.0),
                    (8.0, 38.0, 100.0, 20.0),
                    (108.0, 38.0, 100.0, 20.0),
                    (8.0, 68.0, 100.0, 10.0),
                    (108.0, 68.0, 100.0, 10.0),
                ],
            ),
            after(48.0),
        ],
    );
}

#[test]
fn columns_that_do_not_wrap_after_a_spanner_take_a_pixel_each() {
    // As in Chromium, the content after a spanner that ends below the
    // column height finds no room in the one row, so each of its columns
    // takes a pixel, and the container keeps the column height.
    let pieces = pieces_of(&format!(
        "<div style='{TWO};column-height:20px;column-wrap:nowrap'>\
         <div id=a style='height:30px'></div>\
         <div id=s style='column-span:all;height:10px'></div>\
         <div id=b style='height:6px'></div></div>{AFTER}"
    ));
    let of = |id: &str| -> Vec<Piece> {
        pieces
            .iter()
            .filter(|(name, _)| name == id)
            .map(|(_, rect)| *rect)
            .collect()
    };
    assert_eq!(
        of("a"),
        [(8.0, 8.0, 100.0, 15.0), (108.0, 8.0, 100.0, 15.0)]
    );
    assert_eq!(of("s"), [(8.0, 23.0, 200.0, 10.0)]);
    assert_eq!(
        of("b"),
        (0..6)
            .map(|column| (8.0 + 100.0 * column as f32, 33.0, 100.0, 1.0))
            .collect::<Vec<_>>()
    );
    assert_eq!(of("after"), [(8.0, 28.0, 784.0, 5.0)]);
}

#[test]
fn a_spanner_in_the_gap_after_a_row_starts_the_next_row() {
    check(
        "spanner in a gap",
        &format!(
            "<div style='{TWO};column-height:40px;row-gap:20px'>\
             <div id=s style='column-span:all;height:50px'></div>\
             <div id=t style='column-span:all;height:5px'></div>\
             <div id=a style='height:20px'></div></div>{AFTER}"
        ),
        &[
            ("s", &[(8.0, 8.0, 200.0, 50.0)]),
            ("t", &[(8.0, 68.0, 200.0, 5.0)]),
            ("a", &[(8.0, 73.0, 100.0, 10.0), (108.0, 73.0, 100.0, 10.0)]),
            after(108.0),
        ],
    );
}

#[test]
fn a_wrapper_with_a_background_takes_a_piece_in_each_column_around_its_spanner() {
    check(
        "wrapper",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px'><div id=w style='background:lime'>\
             <div id=a style='height:10px'></div>\
             <div id=s style='column-span:all;height:5px'></div>\
             <div id=b style='height:30px'></div></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 100.0, 5.0), (108.0, 8.0, 100.0, 5.0)]),
            ("s", &[(8.0, 13.0, 200.0, 5.0)]),
            (
                "b",
                &[
                    (8.0, 18.0, 100.0, 10.0),
                    (108.0, 18.0, 100.0, 10.0),
                    (8.0, 38.0, 100.0, 5.0),
                    (108.0, 38.0, 100.0, 5.0),
                ],
            ),
            after(58.0),
        ],
    );
    // The wrapper has a piece in each column it holds content in, one for
    // both of its blocks in a column, and an empty one where its spanner is.
    let pieces = pieces_of(&format!(
        "<div style='{TWO};column-height:20px;row-gap:10px'><div id=w style='background:lime'>\
         <div style='height:10px'></div><div style='column-span:all;height:5px'></div>\
         <div style='height:15px'></div><div style='height:15px'></div></div></div>"
    ));
    let wrapper: Vec<Piece> = pieces
        .iter()
        .filter(|(name, _)| name == "w")
        .map(|(_, rect)| *rect)
        .filter(|rect| rect.3 > 0.0)
        .collect();
    assert_eq!(
        wrapper,
        [
            (8.0, 8.0, 100.0, 5.0),
            (108.0, 8.0, 100.0, 5.0),
            (8.0, 18.0, 100.0, 10.0),
            (108.0, 18.0, 100.0, 10.0),
            (8.0, 38.0, 100.0, 5.0),
            (108.0, 38.0, 100.0, 5.0),
        ]
    );
}

#[test]
fn a_percentage_row_gap_resolves_against_the_container_height() {
    check(
        "row-gap %",
        &format!(
            "<div style='{TWO};height:100px;column-wrap:wrap;row-gap:10%'><div id=a style='height:300px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 100.0),
                    (108.0, 8.0, 100.0, 100.0),
                    (8.0, 118.0, 100.0, 50.0),
                    (108.0, 118.0, 100.0, 50.0),
                ],
            ),
            after(108.0),
        ],
    );
}

#[test]
fn rows_keep_their_lines_when_a_flex_container_measures_them() {
    let spans = (0..7)
        .map(|index| format!("<span id=l{index}>x</span>"))
        .collect::<Vec<_>>()
        .join("<br>");
    let line = |x: f32, y: f32| -> &'static [Piece] { Box::leak(Box::new([(x, y, 10.0, 10.0)])) };
    check(
        "flex",
        &format!(
            "<div style='display:flex;align-items:flex-start'><div id=m style='{TWO};column-height:20px;row-gap:5px'><p style='margin:0'>{spans}</p></div></div>{AFTER}"
        ),
        &[
            ("m", &[(8.0, 8.0, 200.0, 45.0)]),
            ("l0", line(8.0, 8.0)),
            ("l2", line(108.0, 8.0)),
            ("l4", line(8.0, 33.0)),
            ("l6", line(108.0, 33.0)),
            after(53.0),
        ],
    );
}

#[test]
fn an_auto_margin_on_one_side_takes_the_room_left_in_the_column() {
    check(
        "margins",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px'>\
             <div id=l style='width:40px;height:10px;margin-left:auto'></div>\
             <div id=r style='width:40px;height:10px;margin-right:auto'></div></div>{AFTER}"
        ),
        &[
            ("l", &[(68.0, 8.0, 40.0, 10.0)]),
            ("r", &[(108.0, 8.0, 40.0, 10.0)]),
            after(28.0),
        ],
    );
}

#[test]
fn a_content_box_minimum_height_adds_the_padding() {
    check(
        "content-box",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px;min-height:50px;padding:3px;box-sizing:content-box'>\
             <div id=a style='height:30px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[(11.0, 11.0, 100.0, 15.0), (111.0, 11.0, 100.0, 15.0)],
            ),
            after(64.0),
        ],
    );
}

#[test]
fn containers_with_content_the_rows_do_not_place_keep_the_ordinary_columns() {
    // Each of these falls back to the ordinary multicol layout, which lays
    // the marked box out somewhere.
    for (label, style, body) in [
        (
            "inline-block",
            "column-height:20px",
            "<div id=x style='display:inline-block;height:10px'></div>",
        ),
        (
            "atomic in a paragraph",
            "column-height:20px",
            "<p id=x>x<span style='display:inline-block;width:5px;height:5px'></span></p>",
        ),
        (
            "empty box with a margin",
            "column-height:20px",
            "<div style='margin-top:5px'></div><div id=x style='height:10px'></div>",
        ),
        (
            "maximum height",
            "column-wrap:wrap;max-height:30px",
            "<div id=x style='height:100px'></div>",
        ),
        (
            "spanner without a height",
            "column-wrap:wrap",
            "<div id=x style='height:10px'></div><div style='column-span:all;height:5px'></div>",
        ),
        (
            "no room",
            "column-height:20px;width:0",
            "<div id=x style='height:10px'></div>",
        ),
    ] {
        let pieces = pieces_of(&format!("<div style='{TWO};{style}'>{body}</div>"));
        assert!(
            pieces.iter().any(|(name, _)| name == "x"),
            "{label}: {pieces:?}"
        );
    }
}

#[test]
fn a_box_that_avoids_breaks_stays_whole_in_a_balanced_row() {
    check(
        "avoid",
        &format!(
            "<div style='{TWO};column-height:20px'><div id=a style='height:15px;break-inside:avoid'></div></div>{AFTER}"
        ),
        &[("a", &[(8.0, 8.0, 100.0, 15.0)]), after(28.0)],
    );
}

#[test]
fn a_percentage_height_in_a_wrapper_resolves_against_the_wrapper() {
    check(
        "percentage in a wrapper",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px;height:100px'><div style='background:lime'>\
             <div id=a style='height:50%'></div><div id=b style='height:10px'></div></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 100.0, 0.0)]),
            ("b", &[(8.0, 8.0, 100.0, 5.0), (108.0, 8.0, 100.0, 5.0)]),
            after(108.0),
        ],
    );
}

#[test]
fn a_calc_row_gap_mixes_a_length_and_a_percentage() {
    check(
        "row-gap calc",
        &format!(
            "<div style='{TWO};height:100px;column-wrap:wrap;row-gap:calc(5% + 5px)'><div id=a style='height:300px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 100.0),
                    (108.0, 8.0, 100.0, 100.0),
                    (8.0, 118.0, 100.0, 50.0),
                    (108.0, 118.0, 100.0, 50.0),
                ],
            ),
            after(108.0),
        ],
    );
}

#[test]
fn a_maximum_height_bounds_the_rows_of_a_container_with_a_height() {
    check(
        "height and max-height",
        &format!(
            "<div style='{TWO};column-wrap:wrap;column-fill:auto;height:100px;max-height:40px;row-gap:10px'>\
             <div id=a style='height:160px'></div></div>{AFTER}"
        ),
        &[
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 40.0),
                    (108.0, 8.0, 100.0, 40.0),
                    (8.0, 58.0, 100.0, 40.0),
                    (108.0, 58.0, 100.0, 40.0),
                ],
            ),
            after(48.0),
        ],
    );
}

#[test]
fn a_size_contained_paragraph_keeps_its_lines_together() {
    let line = |y: f32| -> &'static [Piece] { Box::leak(Box::new([(8.0, y, 10.0, 10.0)])) };
    check(
        "contained paragraph",
        &format!(
            "<div style='{TWO};column-height:20px;row-gap:10px;column-fill:auto'>\
             <p id=p style='margin:0;contain:size;height:30px'><span id=l0>x</span><br><span id=l1>x</span><br><span id=l2>x</span></p></div>{AFTER}"
        ),
        &[
            ("p", &[(8.0, 8.0, 100.0, 30.0)]),
            ("l0", line(8.0)),
            ("l1", line(18.0)),
            ("l2", line(28.0)),
            after(28.0),
        ],
    );
}

#[test]
fn a_line_before_a_spanner_keeps_its_row_tall_enough() {
    check(
        "line before a spanner",
        &format!(
            "<div style='{TWO};column-height:20px'><p style='margin:0'><span id=l0>x</span></p>\
             <div id=s style='column-span:all;height:5px'></div></div>{AFTER}"
        ),
        &[
            ("l0", &[(8.0, 8.0, 10.0, 10.0)]),
            ("s", &[(8.0, 18.0, 200.0, 5.0)]),
            after(28.0),
        ],
    );
}

#[test]
fn minimum_and_maximum_widths_bound_an_automatic_width_in_a_column() {
    check(
        "min/max width",
        &format!(
            "<div style='{TWO};column-height:20px'>\
             <div id=a style='height:10px;max-width:30px'></div>\
             <div id=b style='height:10px;min-width:150px'></div>\
             <div id=c style='height:10px;max-width:30px;margin-left:auto'></div></div>{AFTER}"
        ),
        &[
            ("a", &[(8.0, 8.0, 30.0, 10.0)]),
            ("b", &[(8.0, 18.0, 150.0, 5.0), (108.0, 8.0, 150.0, 5.0)]),
            ("c", &[(178.0, 13.0, 30.0, 10.0)]),
            after(28.0),
        ],
    );
}

#[test]
fn a_content_box_maximum_width_adds_the_padding() {
    check(
        "content-box max-width",
        &format!(
            "<div style='{TWO};column-height:20px'>\
             <p id=d style='margin:0;height:10px;max-width:20px;padding:0 5px'></p></div>{AFTER}"
        ),
        &[
            ("d", &[(8.0, 8.0, 30.0, 5.0), (108.0, 8.0, 30.0, 5.0)]),
            after(28.0),
        ],
    );
}

#[test]
fn balancing_keeps_the_leading_margin_of_an_unbreakable_box() {
    for (name, style) in [
        ("contained margin", "contain:size"),
        ("avoid margin", "break-inside:avoid"),
    ] {
        check(
            name,
            &format!(
                "<div style='{TWO};column-height:40px'>\
                 <div id=a style='height:15px;margin-top:10px;{style}'></div>\
                 <div id=s style='column-span:all;height:5px'></div></div>{AFTER}"
            ),
            &[
                ("a", &[(8.0, 18.0, 100.0, 15.0)]),
                ("s", &[(8.0, 33.0, 200.0, 5.0)]),
                after(48.0),
            ],
        );
    }
}

#[test]
fn balancing_drops_the_margin_a_column_break_truncates() {
    check(
        "truncated margin",
        &format!(
            "<div style='{TWO};column-height:40px'>\
             <div id=x style='height:5px'></div>\
             <div id=a style='height:15px;margin-top:10px;contain:size'></div>\
             <div id=s style='column-span:all;height:5px'></div></div>{AFTER}"
        ),
        &[
            ("x", &[(8.0, 8.0, 100.0, 5.0)]),
            ("a", &[(108.0, 8.0, 100.0, 15.0)]),
            ("s", &[(8.0, 23.0, 200.0, 5.0)]),
            after(48.0),
        ],
    );
}

#[test]
fn balancing_keeps_the_margin_after_a_forced_break() {
    check(
        "forced margin",
        &format!(
            "<div style='{TWO};column-height:40px'>\
             <div id=x style='height:5px'></div>\
             <div id=a style='height:15px;margin-top:10px;contain:size;break-before:column'></div>\
             <div id=s style='column-span:all;height:5px'></div></div>{AFTER}"
        ),
        &[
            ("x", &[(8.0, 8.0, 100.0, 5.0)]),
            ("a", &[(108.0, 18.0, 100.0, 15.0)]),
            ("s", &[(8.0, 33.0, 200.0, 5.0)]),
            after(48.0),
        ],
    );
}

#[test]
fn unbounded_rows_hold_an_unbreakable_box_whole() {
    check(
        "unbounded contained",
        &format!(
            "<div id=m style='{TWO};column-wrap:wrap'>\
             <div id=a style='height:15px;contain:size'></div></div>{AFTER}"
        ),
        &[
            ("m", &[(8.0, 8.0, 200.0, 15.0)]),
            ("a", &[(8.0, 8.0, 100.0, 15.0)]),
            after(23.0),
        ],
    );
    check(
        "unbounded forced margin",
        &format!(
            "<div id=m style='{TWO};column-wrap:wrap'>\
             <div id=x style='height:5px'></div>\
             <div id=a style='height:15px;margin-top:10px;contain:size;break-before:column'></div></div>{AFTER}"
        ),
        &[
            ("m", &[(8.0, 8.0, 200.0, 25.0)]),
            ("x", &[(8.0, 8.0, 100.0, 5.0)]),
            ("a", &[(108.0, 18.0, 100.0, 15.0)]),
            after(33.0),
        ],
    );
}

#[test]
fn rows_follow_the_height_a_flex_container_allocates() {
    check(
        "flex shrunk",
        &format!(
            "<div style='display:flex;flex-direction:column;height:40px;width:200px'>\
             <div id=m style='height:100px;min-height:0;columns:2;column-gap:0;column-wrap:wrap;column-fill:auto;row-gap:10px'>\
             <div id=a style='height:160px'></div></div></div>{AFTER}"
        ),
        &[
            ("m", &[(8.0, 8.0, 200.0, 40.0)]),
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 40.0),
                    (108.0, 8.0, 100.0, 40.0),
                    (8.0, 58.0, 100.0, 40.0),
                    (108.0, 58.0, 100.0, 40.0),
                ],
            ),
            after(48.0),
        ],
    );
}

/// An outer container with two columns 100px wide and 100px high, 20px
/// apart, around `inner`.
fn in_outer_columns(inner: &str) -> String {
    format!(
        "<div style=\"columns: 2; column-fill: auto; height: 100px; gap: 0 20px; width: 220px\">{inner}</div>"
    )
}

#[test]
fn a_row_that_an_outer_column_does_not_hold_moves_to_the_next_one() {
    // The third row ends 5px above the end of the outer column, which cuts
    // the gap after it: the fourth row starts the next outer column.
    check(
        "move",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 25px\">\
             <div id=a style=\"height: 150px\"></div><div id=b style=\"height: 150px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 95.0)]),
            (
                "a",
                &[
                    (8.0, 8.0, 45.0, 25.0),
                    (63.0, 8.0, 45.0, 25.0),
                    (8.0, 43.0, 45.0, 25.0),
                    (63.0, 43.0, 45.0, 25.0),
                    (8.0, 78.0, 45.0, 25.0),
                    (63.0, 78.0, 45.0, 25.0),
                ],
            ),
            (
                "b",
                &[
                    (128.0, 8.0, 45.0, 25.0),
                    (183.0, 8.0, 45.0, 25.0),
                    (128.0, 43.0, 45.0, 25.0),
                    (183.0, 43.0, 45.0, 25.0),
                    (128.0, 78.0, 45.0, 25.0),
                    (183.0, 78.0, 45.0, 25.0),
                ],
            ),
        ],
    );
}

#[test]
fn rows_taller_than_an_outer_column_are_cut_at_its_end() {
    // The container starts 30px down its outer column. Its first row stays
    // there and goes on in the next outer column; the second row moves to
    // the start of the third one and is cut at its end.
    check(
        "tall",
        &in_outer_columns(
            "<div id=pre style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 150px\">\
             <div id=a style=\"height: 600px\"></div></div><div id=after style=\"height: 5px\"></div>",
        ),
        &[
            (
                "c",
                &[
                    (8.0, 38.0, 100.0, 70.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 100.0),
                    (368.0, 8.0, 100.0, 50.0),
                ],
            ),
            (
                "a",
                &[
                    (8.0, 38.0, 45.0, 70.0),
                    (63.0, 38.0, 45.0, 70.0),
                    (128.0, 8.0, 45.0, 80.0),
                    (183.0, 8.0, 45.0, 80.0),
                    (248.0, 8.0, 45.0, 100.0),
                    (303.0, 8.0, 45.0, 100.0),
                    (368.0, 8.0, 45.0, 50.0),
                    (423.0, 8.0, 45.0, 50.0),
                ],
            ),
            ("after", &[(368.0, 58.0, 100.0, 5.0)]),
        ],
    );
    // A balanced last row is cut the same way.
    check(
        "balanced",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; gap: 10px 0; column-height: 150px\">\
             <div id=a style=\"height: 500px\"></div></div>",
        ),
        &[
            (
                "c",
                &[
                    (8.0, 8.0, 100.0, 100.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 100.0),
                ],
            ),
            (
                "a",
                &[
                    (8.0, 8.0, 50.0, 100.0),
                    (58.0, 8.0, 50.0, 100.0),
                    (128.0, 8.0, 50.0, 50.0),
                    (178.0, 8.0, 50.0, 50.0),
                    (248.0, 8.0, 50.0, 100.0),
                    (298.0, 8.0, 50.0, 100.0),
                ],
            ),
        ],
    );
}

#[test]
fn rows_broken_across_outer_columns_keep_the_insets_at_the_ends() {
    check(
        "insets",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 45px; \
             padding: 5px 0; border: solid; border-width: 2px 0\">\
             <div id=a style=\"height: 300px\"></div></div>",
        ),
        &[
            (
                "c",
                &[
                    (8.0, 8.0, 100.0, 100.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 52.0),
                ],
            ),
            (
                "a",
                &[
                    (8.0, 15.0, 45.0, 45.0),
                    (63.0, 15.0, 45.0, 45.0),
                    (128.0, 8.0, 45.0, 45.0),
                    (183.0, 8.0, 45.0, 45.0),
                    (128.0, 63.0, 45.0, 45.0),
                    (183.0, 63.0, 45.0, 45.0),
                    (248.0, 8.0, 45.0, 30.0),
                ],
            ),
        ],
    );
}

#[test]
fn a_spanner_moves_with_its_row_to_the_next_outer_column() {
    check(
        "spanner",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 13px 0; column-height: 60px\">\
             <div id=a style=\"height: 100px\"></div>\
             <div id=s style=\"column-span: all; height: 20px\"></div>\
             <div id=b style=\"height: 80px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 60.0)]),
            ("a", &[(8.0, 8.0, 50.0, 50.0), (58.0, 8.0, 50.0, 50.0)]),
            ("s", &[(128.0, 8.0, 100.0, 20.0)]),
            ("b", &[(128.0, 28.0, 50.0, 40.0), (178.0, 28.0, 50.0, 40.0)]),
        ],
    );
}

#[test]
fn the_lines_of_a_paragraph_go_on_in_the_rows_of_the_next_outer_column() {
    let spans = (0..14)
        .map(|index| format!("<span id=l{index}>x</span>"))
        .collect::<Vec<_>>()
        .join("<br>");
    let line = |x: f32, y: f32| -> &'static [Piece] { Box::leak(Box::new([(x, y, 10.0, 10.0)])) };
    let ids: Vec<String> = (0..14).map(|index| format!("l{index}")).collect();
    // Three lines to a column, two rows of them in the first outer column
    // and the last two lines in the next one.
    let places = [
        (8.0, 8.0),
        (8.0, 18.0),
        (8.0, 28.0),
        (63.0, 8.0),
        (63.0, 18.0),
        (63.0, 28.0),
        (8.0, 48.0),
        (8.0, 58.0),
        (8.0, 68.0),
        (63.0, 48.0),
        (63.0, 58.0),
        (63.0, 68.0),
        (128.0, 8.0),
        (128.0, 18.0),
    ];
    let mut expected: Vec<(&str, &[Piece])> = ids
        .iter()
        .zip(places)
        .map(|(id, (x, y))| (id.as_str(), line(x, y)))
        .collect();
    expected.push(("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 30.0)]));
    check(
        "paragraph",
        &in_outer_columns(&format!(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px\">\
             <p style=\"margin: 0\">{spans}</p></div>"
        )),
        &expected,
    );
}

#[test]
fn the_first_row_starts_where_the_container_does_and_goes_on_in_the_next_outer_column() {
    // Only 2px of the outer column are left: the first row starts there all
    // the same and goes on in the next outer column, as in Chromium.
    check(
        "first row",
        &in_outer_columns(
            "<div id=pre style=\"height: 98px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
             <div id=a style=\"height: 200px\"></div></div>",
        ),
        &[
            (
                "c",
                &[
                    (8.0, 106.0, 100.0, 2.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 40.0),
                ],
            ),
            (
                "a",
                &[
                    (8.0, 106.0, 45.0, 2.0),
                    (63.0, 106.0, 45.0, 2.0),
                    (128.0, 8.0, 45.0, 38.0),
                    (183.0, 8.0, 45.0, 38.0),
                    (128.0, 56.0, 45.0, 40.0),
                    (183.0, 56.0, 45.0, 40.0),
                    (248.0, 8.0, 45.0, 40.0),
                ],
            ),
        ],
    );
}

#[test]
fn a_spanner_the_rest_of_its_row_does_not_hold_starts_the_next_outer_column() {
    check(
        "spanner after a balanced row",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
             <div id=a style=\"height: 150px\"></div>\
             <div id=s style=\"column-span: all; height: 30px\"></div>\
             <div id=b style=\"height: 60px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 90.0)]),
            (
                "a",
                &[
                    (8.0, 8.0, 45.0, 40.0),
                    (63.0, 8.0, 45.0, 40.0),
                    (8.0, 58.0, 45.0, 35.0),
                    (63.0, 58.0, 45.0, 35.0),
                ],
            ),
            ("s", &[(128.0, 8.0, 100.0, 30.0)]),
            (
                "b",
                &[
                    (128.0, 38.0, 45.0, 10.0),
                    (183.0, 38.0, 45.0, 10.0),
                    (128.0, 58.0, 45.0, 40.0),
                ],
            ),
        ],
    );
    // A spanner taller than a row stays in the outer column that holds it.
    check(
        "tall spanner",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
             <div id=a style=\"height: 70px\"></div>\
             <div id=s style=\"column-span: all; height: 45px\"></div>\
             <div id=b style=\"height: 60px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 40.0)]),
            ("a", &[(8.0, 8.0, 45.0, 35.0), (63.0, 8.0, 45.0, 35.0)]),
            ("s", &[(8.0, 58.0, 100.0, 45.0)]),
            ("b", &[(128.0, 8.0, 45.0, 40.0), (183.0, 8.0, 45.0, 20.0)]),
        ],
    );
}

#[test]
fn an_outer_column_end_cuts_a_spanner_that_reaches_past_it() {
    check(
        "cut spanner",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 5px 10px; column-height: 45px\">\
             <div id=a style=\"height: 90px\"></div>\
             <div id=s style=\"column-span: all; height: 60px\"></div>\
             <div id=b style=\"height: 40px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 45.0)]),
            ("a", &[(8.0, 8.0, 45.0, 45.0), (63.0, 8.0, 45.0, 45.0)]),
            ("s", &[(8.0, 58.0, 100.0, 50.0), (128.0, 8.0, 100.0, 10.0)]),
            ("b", &[(128.0, 18.0, 45.0, 35.0), (183.0, 18.0, 45.0, 5.0)]),
        ],
    );
}

#[test]
fn rows_the_strategy_does_not_lay_out_keep_the_ordinary_nested_columns() {
    // An empty box whose margins collapse through it keeps the container
    // off the rows, in the outer columns too: the ordinary nested layout
    // still breaks it across them, starting with the whole first outer
    // column, as Chromium's box does.
    let pieces = pieces_of(&in_outer_columns(
        "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
         <div style=\"margin: 5px 0\"></div><div style=\"height: 250px\"></div></div>",
    ));
    let boxes: Vec<Piece> = pieces
        .iter()
        .filter(|(id, _)| id == "c")
        .map(|(_, rect)| *rect)
        .collect();
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    assert_eq!(boxes[0], (8.0, 8.0, 100.0, 100.0));
    assert_eq!((boxes[1].0, boxes[1].1), (128.0, 8.0));
}

#[test]
fn a_bottom_padding_the_outer_column_has_no_room_for_moves_to_the_next_one() {
    // The rows fit in the first outer column and only the bottom padding
    // reaches past it: the box ends after the rows, and the padding takes
    // the next outer column.
    check(
        "padding past the end",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px; padding-bottom: 80px\">\
             <div id=a style=\"height: 60px\"></div></div>",
        ),
        &[
            ("c", &[(8.0, 8.0, 100.0, 40.0), (128.0, 8.0, 100.0, 80.0)]),
            ("a", &[(8.0, 8.0, 45.0, 40.0), (63.0, 8.0, 45.0, 20.0)]),
        ],
    );
    check(
        "padding after the second row",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px; padding-bottom: 20px\">\
             <div id=a style=\"height: 160px\"></div></div>",
        ),
        &[("c", &[(8.0, 8.0, 100.0, 90.0), (128.0, 8.0, 100.0, 20.0)])],
    );
    check(
        "padding after a later outer column",
        "<div style=\"columns: 3; column-fill: auto; height: 100px; gap: 0 20px; width: 340px\">\
         <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px; padding-bottom: 20px\">\
         <div id=a style=\"height: 320px\"></div></div></div>",
        &[(
            "c",
            &[
                (8.0, 8.0, 100.0, 100.0),
                (128.0, 8.0, 100.0, 90.0),
                (248.0, 8.0, 100.0, 20.0),
            ],
        )],
    );
}

#[test]
fn a_container_that_fits_below_earlier_content_keeps_its_offset() {
    // The rows fit in the rest of the outer column: the next sibling
    // follows the container's box, not the top of the column.
    check(
        "fits",
        &in_outer_columns(
            "<div id=p style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
             <div id=a style=\"height: 20px\"></div></div>\
             <div id=n style=\"height: 10px\"></div>",
        ),
        &[
            ("c", &[(8.0, 38.0, 100.0, 40.0)]),
            ("a", &[(8.0, 38.0, 45.0, 20.0)]),
            ("n", &[(8.0, 78.0, 100.0, 10.0)]),
        ],
    );
    check(
        "fits with padding and margin",
        &in_outer_columns(
            "<div id=p style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px; padding: 5px 0; margin-bottom: 3px\">\
             <div id=a style=\"height: 60px\"></div></div>\
             <div id=n style=\"height: 10px\"></div>",
        ),
        &[
            ("c", &[(8.0, 38.0, 100.0, 50.0)]),
            ("a", &[(8.0, 43.0, 45.0, 40.0), (63.0, 43.0, 45.0, 20.0)]),
            ("n", &[(8.0, 91.0, 100.0, 10.0)]),
        ],
    );
}

#[test]
fn an_outer_column_end_does_not_cut_a_monolithic_spanner() {
    let page = |style: &str| {
        in_outer_columns(&format!(
            "<div style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px\">\
             <div id=a style=\"height: 50px\"></div>\
             <div id=s style=\"column-span: all; contain: size; {style}\"></div>\
             <div id=b style=\"height: 30px\"></div></div>"
        ))
    };
    // The rest of the outer column holds it, with its margins.
    check(
        "fits",
        &page("height: 20px; margin: 4px 0 6px"),
        &[
            ("c", &[(8.0, 38.0, 100.0, 70.0), (128.0, 8.0, 100.0, 30.0)]),
            ("s", &[(8.0, 82.0, 100.0, 20.0)]),
            ("b", &[(128.0, 8.0, 45.0, 30.0)]),
        ],
    );
    // The rest of the outer column does not hold it: it starts the next.
    check(
        "moves",
        &page("height: 60px"),
        &[
            (
                "c",
                &[
                    (8.0, 38.0, 100.0, 70.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 30.0),
                ],
            ),
            ("s", &[(128.0, 8.0, 100.0, 60.0)]),
            (
                "b",
                &[
                    (128.0, 68.0, 45.0, 10.0),
                    (183.0, 68.0, 45.0, 10.0),
                    (248.0, 8.0, 45.0, 10.0),
                ],
            ),
        ],
    );
    // Longer than an outer column, it overflows the one it starts, without
    // its margin, and what follows starts the next.
    check(
        "overflows",
        &page("height: 150px; margin-top: 5px"),
        &[
            (
                "c",
                &[
                    (8.0, 38.0, 100.0, 70.0),
                    (128.0, 8.0, 100.0, 150.0),
                    (248.0, 8.0, 100.0, 30.0),
                ],
            ),
            ("s", &[(128.0, 8.0, 100.0, 150.0)]),
            ("b", &[(248.0, 8.0, 45.0, 30.0)]),
        ],
    );
    check(
        "overflows at the end",
        &in_outer_columns(
            "<div style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px\">\
             <div style=\"height: 50px\"></div>\
             <div id=s style=\"column-span: all; contain: size; height: 150px\"></div></div>\
             <div id=n style=\"height: 10px\"></div>",
        ),
        &[
            ("c", &[(8.0, 38.0, 100.0, 70.0), (128.0, 8.0, 100.0, 150.0)]),
            ("s", &[(128.0, 8.0, 100.0, 150.0)]),
            ("n", &[(248.0, 8.0, 100.0, 10.0)]),
        ],
    );
}

#[test]
fn a_spanner_that_avoids_a_break_inside_moves_to_the_next_outer_column() {
    let page = |style: &str| {
        in_outer_columns(&format!(
            "<div style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px\">\
             <div id=a style=\"height: 50px\"></div>\
             <div id=s style=\"column-span: all; margin-top: 5px; {style}\"></div>\
             <div id=b style=\"height: 30px\"></div></div>"
        ))
    };
    for avoid in ["avoid", "avoid-column"] {
        check(
            avoid,
            &page(&format!("break-inside: {avoid}; height: 60px")),
            &[
                ("s", &[(128.0, 8.0, 100.0, 60.0)]),
                (
                    "b",
                    &[
                        (128.0, 68.0, 45.0, 10.0),
                        (183.0, 68.0, 45.0, 10.0),
                        (248.0, 8.0, 45.0, 10.0),
                    ],
                ),
            ],
        );
    }
    // Longer than an outer column, it is cut where the next one ends.
    check(
        "longer",
        &page("break-inside: avoid; height: 150px"),
        &[
            (
                "c",
                &[
                    (8.0, 38.0, 100.0, 70.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 70.0),
                ],
            ),
            (
                "s",
                &[(128.0, 8.0, 100.0, 100.0), (248.0, 8.0, 100.0, 50.0)],
            ),
            ("b", &[(248.0, 58.0, 45.0, 20.0), (303.0, 58.0, 45.0, 10.0)]),
        ],
    );
}

#[test]
fn negative_margins_move_a_spanner_without_shortening_it() {
    let inner = "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px; width: 100px\">\
         <div id=a style=\"height: 30px\"></div>\
         <div id=s style=\"column-span: all; height: 60px; margin-bottom: -20px; margin-top: -10px\"></div>\
         <div id=b style=\"height: 30px\"></div></div>";
    check(
        "negative margins",
        inner,
        &[
            ("s", &[(8.0, 48.0, 100.0, 60.0)]),
            (
                "b",
                &[
                    (8.0, 88.0, 45.0, 10.0),
                    (63.0, 88.0, 45.0, 10.0),
                    (8.0, 108.0, 45.0, 10.0),
                ],
            ),
        ],
    );
    check(
        "negative margins in outer columns",
        &in_outer_columns(&inner.replace(" width: 100px", "")),
        &[
            ("c", &[(8.0, 8.0, 100.0, 100.0), (128.0, 8.0, 100.0, 40.0)]),
            ("s", &[(8.0, 48.0, 100.0, 60.0)]),
            (
                "b",
                &[
                    (8.0, 88.0, 45.0, 10.0),
                    (63.0, 88.0, 45.0, 10.0),
                    (128.0, 8.0, 45.0, 10.0),
                ],
            ),
        ],
    );
}

#[test]
fn rows_after_a_spanner_taller_than_every_outer_column_counted_still_follow() {
    // The rows past the outer columns the layout counts follow one another,
    // so the layout ends.
    let pieces = pieces_of(&in_outer_columns(
        "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 40px\">\
         <div id=s style=\"column-span: all; height: 200000px\"></div>\
         <div id=b style=\"height: 30px\"></div>\
         <div id=t style=\"column-span: all; height: 10px\"></div>\
         <div id=d style=\"height: 30px\"></div></div>",
    ));
    assert!(pieces.iter().any(|(id, _)| id == "d"), "{pieces:?}");
}

#[test]
fn a_paragraph_spanner_breaks_between_its_lines_at_an_outer_column_end() {
    let page = |style: &str| {
        format!(
            "<div style=\"columns: 2; column-fill: auto; height: 100px; gap: 0 20px; width: 220px; font: 20px/20px Ahem\">\
             <div style=\"height: 30px\"></div>\
             <div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px\">\
             <div id=a style=\"height: 50px\"></div>\
             <div id=s style=\"column-span: all;{style}\">\
             <span id=x>X</span><br><span id=y>Y</span><br><span id=w>Z</span></div>\
             <div id=b style=\"height: 30px\"></div></div></div>"
        )
    };
    // Two lines fit, but the widows leave one: no break between lines is
    // allowed, so the paragraph moves to the next outer column whole.
    check(
        "orphans and widows",
        &page(""),
        &[
            (
                "c",
                &[
                    (8.0, 38.0, 100.0, 70.0),
                    (128.0, 8.0, 100.0, 100.0),
                    (248.0, 8.0, 100.0, 30.0),
                ],
            ),
            ("s", &[(128.0, 8.0, 100.0, 60.0)]),
            ("x", &[(128.0, 8.0, 20.0, 20.0)]),
            ("y", &[(128.0, 28.0, 20.0, 20.0)]),
            ("w", &[(128.0, 48.0, 20.0, 20.0)]),
            (
                "b",
                &[
                    (128.0, 68.0, 45.0, 10.0),
                    (183.0, 68.0, 45.0, 10.0),
                    (248.0, 8.0, 45.0, 10.0),
                ],
            ),
        ],
    );
    // One line may stay: the rest goes on at the top of the next outer
    // column.
    check(
        "a line in each",
        &page("orphans: 1; widows: 1"),
        &[
            ("c", &[(8.0, 38.0, 100.0, 70.0), (128.0, 8.0, 100.0, 70.0)]),
            ("x", &[(8.0, 78.0, 20.0, 20.0)]),
            ("y", &[(128.0, 8.0, 20.0, 20.0)]),
            ("w", &[(128.0, 28.0, 20.0, 20.0)]),
            ("b", &[(128.0, 48.0, 45.0, 30.0)]),
        ],
    );
    // A paragraph that avoids a break inside it moves on whole, and breaks
    // between its lines only where it is longer than an outer column.
    check(
        "avoid",
        &page("orphans: 1; widows: 1; break-inside: avoid"),
        &[
            ("s", &[(128.0, 8.0, 100.0, 60.0)]),
            ("x", &[(128.0, 8.0, 20.0, 20.0)]),
            ("w", &[(128.0, 48.0, 20.0, 20.0)]),
        ],
    );
    check(
        "avoid but taller",
        &page("orphans: 1; widows: 1; break-inside: avoid").replace(
            "<span id=w>Z</span>",
            "Z<br>A<br>B<br>C<br><span id=w>D</span>",
        ),
        &[
            ("x", &[(128.0, 8.0, 20.0, 20.0)]),
            ("w", &[(248.0, 28.0, 20.0, 20.0)]),
            ("b", &[(248.0, 48.0, 45.0, 30.0)]),
        ],
    );
    // A paragraph the outer column holds stays whole where it is.
    check(
        "fits",
        &in_outer_columns(
            "<div id=c style=\"columns: 2; column-fill: auto; gap: 10px; column-height: 30px; font: 10px/10px Ahem\">\
             <div style=\"height: 50px\"></div>\
             <div style=\"column-span: all\"><span id=x>X</span><br><span id=y>Y</span></div></div>",
        ),
        &[
            ("x", &[(8.0, 48.0, 10.0, 10.0)]),
            ("y", &[(8.0, 58.0, 10.0, 10.0)]),
        ],
    );
    check(
        "margins",
        &page("orphans: 1; widows: 1; margin-top: 5px; margin-bottom: 7px"),
        &[
            ("c", &[(8.0, 38.0, 100.0, 70.0), (128.0, 8.0, 100.0, 70.0)]),
            ("x", &[(8.0, 83.0, 20.0, 20.0)]),
            ("y", &[(128.0, 8.0, 20.0, 20.0)]),
            ("w", &[(128.0, 28.0, 20.0, 20.0)]),
            ("b", &[(128.0, 55.0, 45.0, 23.0), (183.0, 55.0, 45.0, 7.0)]),
        ],
    );
}

#[test]
fn a_column_container_in_the_rows_fills_its_columns_in_each_piece() {
    let page = |container: &str, inner: &str| {
        format!(
            "<div style=\"width: 100px\">\
             <div id=o style=\"columns: 2; gap: 10px 0; column-height: 60px; column-wrap: wrap;{container}\">\
             <div id=i style=\"columns: 2; gap: 0\"><div id=g style=\"height: 360px\"></div></div>{inner}</div></div>"
        )
    };
    let inner_rows: &[Piece] = &[
        (8.0, 8.0, 50.0, 60.0),
        (58.0, 8.0, 50.0, 60.0),
        (8.0, 78.0, 50.0, 30.0),
        (58.0, 78.0, 50.0, 30.0),
    ];
    let content: &[Piece] = &[
        (8.0, 8.0, 25.0, 60.0),
        (33.0, 8.0, 25.0, 60.0),
        (58.0, 8.0, 25.0, 60.0),
        (83.0, 8.0, 25.0, 60.0),
        (8.0, 78.0, 25.0, 30.0),
        (33.0, 78.0, 25.0, 30.0),
        (58.0, 78.0, 25.0, 30.0),
        (83.0, 78.0, 25.0, 30.0),
    ];
    // The last row balances: each piece holds two columns of its length.
    check(
        "balanced",
        &page("", ""),
        &[
            ("o", &[(8.0, 8.0, 100.0, 130.0)]),
            ("i", inner_rows),
            ("g", content),
        ],
    );
    check(
        "container height",
        &page(" height: 100px", ""),
        &[
            ("o", &[(8.0, 8.0, 100.0, 100.0)]),
            ("i", inner_rows),
            ("g", content),
        ],
    );
    // Right to left, its columns start at the right and a narrower child
    // stands at the right of its column.
    check(
        "right to left",
        &page("", "")
            .replace("gap: 0\"", "gap: 0; direction: rtl\"")
            .replace("height: 360px\"", "height: 360px; width: 20px\""),
        &[
            ("i", inner_rows),
            (
                "g",
                &[
                    (38.0, 8.0, 20.0, 60.0),
                    (13.0, 8.0, 20.0, 60.0),
                    (88.0, 8.0, 20.0, 60.0),
                    (63.0, 8.0, 20.0, 60.0),
                    (38.0, 78.0, 20.0, 30.0),
                    (13.0, 78.0, 20.0, 30.0),
                    (88.0, 78.0, 20.0, 30.0),
                    (63.0, 78.0, 20.0, 30.0),
                ],
            ),
        ],
    );
    // A flex container measures the rows again after laying them out.
    check(
        "flex",
        &page("", "")
            .replace(
                "<div style=\"width: 100px\">",
                "<div style=\"display: flex; align-items: flex-start; width: 100px\">",
            )
            .replace("column-wrap: wrap;", "column-wrap: wrap; width: 100px;"),
        &[("i", inner_rows), ("g", content)],
    );
    // Content after it shares the balanced last row.
    check(
        "followed",
        &page("", "<div id=n style=\"height: 20px\"></div>").replace("360px", "300px"),
        &[
            (
                "i",
                &[
                    (8.0, 8.0, 50.0, 60.0),
                    (58.0, 8.0, 50.0, 60.0),
                    (8.0, 78.0, 50.0, 25.0),
                    (58.0, 78.0, 50.0, 5.0),
                ],
            ),
            (
                "g",
                &[
                    (8.0, 8.0, 25.0, 60.0),
                    (33.0, 8.0, 25.0, 60.0),
                    (58.0, 8.0, 25.0, 60.0),
                    (83.0, 8.0, 25.0, 60.0),
                    (8.0, 78.0, 25.0, 25.0),
                    (33.0, 78.0, 25.0, 25.0),
                    (58.0, 78.0, 25.0, 5.0),
                    (83.0, 78.0, 25.0, 5.0),
                ],
            ),
            ("n", &[(58.0, 83.0, 50.0, 20.0)]),
        ],
    );
}
