//! A multicol container in a vertical writing mode divides its physical
//! height into columns, which follow one another down the page, and fills
//! them along its block axis, the physical x axis (CSS Multi-column 1 §2;
//! CSS Writing Modes 4 §7).
//!
//! The expected rectangles are the ones Chromium gives the same markup in an
//! 800px by 600px viewport with a body margin of 8px, `div` boxes sized by
//! their border box and the Ahem font at 10px with a 10px line height: the
//! left, top, width and height of each piece of the border box of an element
//! with an `id`, as `getClientRects` lists them.

use raikiri_dom::PaintEvent;
use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The left, top, width and height of a box.
type Rect = (f32, f32, f32, f32);

/// A writing mode, the children of a container in it and the pieces they
/// paint.
type Case = (&'static str, &'static str, &'static [(&'static str, Rect)]);

const AHEM: &[u8] = include_bytes!("data/text-autospace/Ahem.ttf");

/// The style of every test document but [`a_vertical_root_lays_its_multicol_children_in_columns`].
const STYLE: &str = "@page{size:800px 600px;margin:0}\
     body{margin:8px;font:10px/10px Ahem}div{box-sizing:border-box}";

/// What the first page of `body`, laid out on 800px by 600px pages under
/// `style`, paints: each piece of the box of each element with an `id`, cut
/// by the clips around it, as a piece of a box broken between columns paints
/// the whole box clipped to its column, and the column rules.
fn painted(style: &str, body: &str) -> (Vec<(String, Rect)>, Vec<Rect>) {
    let html = format!(
        "<!DOCTYPE html><html><head><style>{style}</style></head><body>{body}</body></html>"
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
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    let mut clips: Vec<Rect> = Vec::new();
    let mut pieces = Vec::new();
    let mut rules = Vec::new();
    for event in page.paint_order() {
        match event {
            PaintEvent::PushClip(clip, _) => {
                let r = clip.rect;
                let (x0, x1) = if clip.clip_x {
                    (r.x, r.x + r.width)
                } else {
                    (f32::NEG_INFINITY, f32::INFINITY)
                };
                let (y0, y1) = if clip.clip_y {
                    (r.y, r.y + r.height)
                } else {
                    (f32::NEG_INFINITY, f32::INFINITY)
                };
                clips.push((x0, y0, x1, y1));
            }
            PaintEvent::PopClip => {
                clips.pop();
            }
            PaintEvent::Box(fragment) => {
                let Some(id) = dom.attr(fragment.node(), "id") else {
                    continue;
                };
                let r = fragment.rect();
                let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
                for clip in &clips {
                    (x0, y0) = (x0.max(clip.0), y0.max(clip.1));
                    (x1, y1) = (x1.min(clip.2), y1.min(clip.3));
                }
                if x1 > x0 && y1 > y0 {
                    pieces.push((id.to_owned(), (x0, y0, x1 - x0, y1 - y0)));
                }
            }
            PaintEvent::ColumnRule(rule) => {
                let r = rule.rect;
                rules.push((r.x, r.y, r.width, r.height));
            }
            _ => {}
        }
    }
    (pieces, rules)
}

/// Whether two rectangles agree to within 0.05px, which Chromium's layout
/// units round to.
fn same(a: Rect, b: Rect) -> bool {
    [(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)]
        .iter()
        .all(|(a, b)| (a - b).abs() <= 0.05)
}

/// Check that the pieces of each `id` in `expected` are exactly the ones
/// listed for it.
fn check_pieces(pieces: &[(String, Rect)], body: &str, expected: &[(&str, Rect)]) {
    let mut ids: Vec<&str> = expected.iter().map(|&(id, _)| id).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let mut got: Vec<Rect> = pieces
            .iter()
            .filter(|(seen, _)| seen == id)
            .map(|(_, rect)| *rect)
            .collect();
        for &(_, want) in expected.iter().filter(|&&(seen, _)| seen == id) {
            let found = got.iter().position(|&rect| same(rect, want));
            let index = found
                .unwrap_or_else(|| panic!("#{id} has no piece {want:?} among {got:?}, in {body}"));
            got.remove(index);
        }
        assert!(got.is_empty(), "#{id} has more pieces {got:?}, in {body}");
    }
}

/// Lay out `body` and check that the pieces of each `id` in `expected` are
/// exactly the ones listed for it.
fn check(body: &str, expected: &[(&str, Rect)]) {
    check_pieces(&painted(STYLE, body).0, body, expected);
}

#[test]
fn two_blocks_balance_into_two_columns_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 8.0, 80.0, 195.0)),
            ("b", (8.0, 213.0, 80.0, 195.0)),
        ],
    );
}

#[test]
fn two_blocks_balance_into_two_columns_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (28.0, 8.0, 80.0, 195.0)),
            ("b", (28.0, 213.0, 80.0, 195.0)),
        ],
    );
}

#[test]
fn auto_fill_fills_the_first_column_first_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px;column-fill:auto"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 8.0, 80.0, 195.0)),
            ("b", (88.0, 8.0, 20.0, 195.0)),
            ("b", (8.0, 213.0, 60.0, 195.0)),
        ],
    );
}

#[test]
fn auto_fill_fills_the_first_column_first_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:400px;columns:2;column-gap:10px;column-fill:auto"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (28.0, 8.0, 80.0, 195.0)),
            ("b", (8.0, 8.0, 20.0, 195.0)),
            ("b", (48.0, 213.0, 60.0, 195.0)),
        ],
    );
}

#[test]
fn an_auto_block_size_takes_the_balanced_columns_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 80.0, 400.0)),
            ("a", (8.0, 8.0, 80.0, 195.0)),
            ("b", (8.0, 213.0, 80.0, 195.0)),
        ],
    );
}

#[test]
fn an_auto_block_size_takes_the_balanced_columns_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=b style="width:80px"></div><div id=c style="width:40px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (28.0, 8.0, 80.0, 195.0)),
            ("b", (8.0, 8.0, 20.0, 195.0)),
            ("b", (48.0, 213.0, 60.0, 195.0)),
            ("c", (8.0, 213.0, 40.0, 195.0)),
        ],
    );
}

#[test]
fn a_long_block_breaks_between_columns_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:150px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 8.0, 75.0, 195.0)),
            ("a", (8.0, 213.0, 75.0, 195.0)),
        ],
    );
}

#[test]
fn a_long_block_breaks_between_columns_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:150px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (33.0, 8.0, 75.0, 195.0)),
            ("a", (33.0, 213.0, 75.0, 195.0)),
        ],
    );
}

#[test]
fn three_columns_share_the_content_evenly() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:60px;height:300px;columns:3;column-gap:0"><div id=a style="width:40px;height:50px"></div><div id=b style="width:40px"></div><div id=c style="width:40px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 60.0, 300.0)),
            ("a", (8.0, 8.0, 40.0, 50.0)),
            ("b", (8.0, 108.0, 40.0, 100.0)),
            ("c", (8.0, 208.0, 40.0, 100.0)),
        ],
    );
}

#[test]
fn column_width_sets_the_column_count() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:400px;column-width:100px;column-gap:20px"><div id=a style="width:80px"></div><div id=b style="width:80px"></div><div id=c style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (28.0, 8.0, 80.0, 120.0)),
            ("b", (28.0, 148.0, 80.0, 120.0)),
            ("c", (28.0, 288.0, 80.0, 120.0)),
        ],
    );
}

#[test]
fn rtl_direction_puts_the_first_column_at_the_bottom() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:400px;width:100px;columns:2;column-gap:10px;direction:rtl"><div id=a style="width:80px;height:100px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 308.0, 80.0, 100.0)),
            ("b", (8.0, 8.0, 80.0, 195.0)),
        ],
    );
}

#[test]
fn a_padded_paragraph_breaks_between_lines_before_a_forced_break() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;width:60px;columns:3;column-gap:0;padding:5px 3px 7px 9px"><p id=p style="margin:0;padding-left:4px">XX XXX XXXXX XX XXXX XXXX X XX XXX XXXXX XX</p><div id=b style="break-before:column;width:10px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 60.0, 300.0)),
            ("p", (17.0, 13.0, 30.0, 96.0)),
            ("p", (17.0, 109.0, 30.0, 96.0)),
            ("b", (17.0, 205.0, 10.0, 96.0)),
        ],
    );
}

#[test]
fn auto_fill_without_a_block_size_keeps_one_column() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:400px;columns:4;column-gap:20px;column-fill:auto"><div id=a style="margin-right:5px;width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 85.0, 400.0)),
            ("a", (8.0, 8.0, 80.0, 85.0)),
        ],
    );
}

#[test]
fn margins_between_blocks_collapse_and_truncate_at_column_starts() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;height:300px;columns:3;column-gap:20px"><div id=a style="margin-left:5px;margin-top:10px;width:80px"></div><div id=b style="margin-left:10px;width:50px"></div><div id=c style="margin-left:5px;margin-right:10px;width:50px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 66.672, 300.0)),
            ("a", (8.0, 18.0, 66.672, 76.656)),
            ("a", (61.344, 124.672, 13.328, 76.656)),
            ("b", (8.0, 114.672, 48.344, 86.656)),
            ("b", (73.016, 221.328, 1.656, 86.656)),
            ("c", (13.016, 221.328, 50.0, 86.656)),
        ],
    );
}

#[test]
fn adjacent_spanners_collapse_their_margins() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;height:300px;width:60px;columns:4;column-gap:0"><p id=p style="margin:0">XXX X XXX X XX</p><div id=s style="margin-left:10px;column-span:all;width:20px"></div><div id=u style="margin-right:5px;column-span:all;width:10px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 60.0, 300.0)),
            ("p", (48.0, 8.0, 20.0, 75.0)),
            ("p", (58.0, 83.0, 10.0, 75.0)),
            ("s", (28.0, 8.0, 20.0, 300.0)),
            ("u", (8.0, 8.0, 10.0, 300.0)),
        ],
    );
}

#[test]
fn padding_and_border_of_the_container_inset_the_columns() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px;padding:5px;border:3px solid"><div id=a style="width:80px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (16.0, 16.0, 80.0, 187.0)),
            ("b", (16.0, 213.0, 80.0, 187.0)),
        ],
    );
}

#[test]
fn a_spanner_splits_the_columns_into_rows_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=s style="column-span:all;width:20px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 8.0, 40.0, 195.0)),
            ("a", (8.0, 213.0, 40.0, 195.0)),
            ("s", (48.0, 8.0, 20.0, 400.0)),
            ("b", (68.0, 8.0, 40.0, 195.0)),
            ("b", (68.0, 213.0, 40.0, 195.0)),
        ],
    );
}

#[test]
fn a_spanner_splits_the_columns_into_rows_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="width:80px"></div><div id=s style="column-span:all;width:20px"></div><div id=b style="width:80px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (68.0, 8.0, 40.0, 195.0)),
            ("a", (68.0, 213.0, 40.0, 195.0)),
            ("s", (48.0, 8.0, 20.0, 400.0)),
            ("b", (8.0, 8.0, 40.0, 195.0)),
            ("b", (8.0, 213.0, 40.0, 195.0)),
        ],
    );
}

#[test]
fn a_paragraph_breaks_between_its_lines_in_vertical_lr() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:40px;height:200px;columns:2;column-gap:10px"><p id=p style="margin:0">XXX XXX XXX XXX XXX XXX XXX XXX</p></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("p", (8.0, 8.0, 20.0, 95.0)),
            ("p", (8.0, 113.0, 20.0, 95.0)),
        ],
    );
}

#[test]
fn a_paragraph_breaks_between_its_lines_in_vertical_rl() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:40px;height:200px;columns:2;column-gap:10px"><p id=p style="margin:0">XXX XXX XXX XXX XXX XXX XXX XXX</p></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("p", (28.0, 8.0, 20.0, 95.0)),
            ("p", (28.0, 113.0, 20.0, 95.0)),
        ],
    );
}

#[test]
fn a_paragraph_sets_the_auto_block_size_of_the_container() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;height:200px;columns:2;column-gap:10px"><p id=p style="margin:0">XXX XXX XXX XXX XXX XXX XXX XXX</p></div>"#,
        &[
            ("m", (8.0, 8.0, 20.0, 200.0)),
            ("p", (8.0, 8.0, 20.0, 95.0)),
            ("p", (8.0, 113.0, 20.0, 95.0)),
        ],
    );
}

#[test]
fn logical_sizes_and_margins_map_through_the_vertical_writing_mode() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:400px;columns:2;column-gap:10px"><div id=a style="block-size:80px"></div><div id=s style="column-span:all;block-size:20px;margin-block-start:4px"></div><div id=b style="block-size:60px;padding-inline-start:5px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 400.0)),
            ("a", (8.0, 8.0, 40.0, 195.0)),
            ("a", (8.0, 213.0, 40.0, 195.0)),
            ("s", (52.0, 8.0, 20.0, 400.0)),
            ("b", (72.0, 8.0, 30.0, 195.0)),
            ("b", (72.0, 213.0, 30.0, 195.0)),
        ],
    );
}

#[test]
fn a_box_that_avoids_a_break_starts_the_next_column() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;columns:3;inline-size:300px;block-size:30px"><div id=a style="min-block-size:40px;break-inside:avoid"></div><div id=b style="min-block-size:40px;break-inside:avoid"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 30.0, 300.0)),
            ("a", (8.0, 8.0, 30.0, 93.328)),
            ("a", (28.0, 111.328, 10.0, 93.328)),
            ("b", (8.0, 214.672, 30.0, 93.328)),
            ("b", (28.0, 318.0, 10.0, 93.328)),
        ],
    );
}

#[test]
fn boxes_that_avoid_a_break_lengthen_the_balanced_columns() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;columns:3;inline-size:500px"><div id=a style="min-block-size:40px;break-inside:avoid">X<br>X</div><div id=b style="min-block-size:40px;break-inside:avoid">X<br>X</div></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 500.0)),
            ("a", (8.0, 8.0, 40.0, 160.0)),
            ("b", (8.0, 178.0, 40.0, 160.0)),
        ],
    );
}

#[test]
fn a_vertical_root_lays_its_multicol_children_in_columns() {
    let style = "@page{size:800px 600px;margin:0}html,body{writing-mode:vertical-rl;margin:0}\
                 body{font:10px/10px Ahem}";
    let body = r#"<div id=m style="columns:3;inline-size:500px"><div id=a style="min-block-size:40px">X<br>X<br>X<br>X</div><div id=b style="min-block-size:40px">X<br>X<br>X<br>X</div></div>"#;
    check_pieces(
        &painted(style, body).0,
        body,
        &[
            ("m", (760.0, 0.0, 40.0, 500.0)),
            ("a", (760.0, 0.0, 40.0, 160.0)),
            ("b", (760.0, 170.0, 40.0, 160.0)),
        ],
    );
}

#[test]
fn the_container_breaks_its_own_lines_between_columns() {
    // The line boxes of the span give the inline extent of each line in its
    // column.
    let body = r#"<div id=m style="writing-mode:vertical-rl;width:60px;height:200px;columns:2;column-gap:10px"><span id=s>XXX XXX XXX XXX XXX XXX XXX X</span></div>"#;
    let (pieces, _) = painted(STYLE, body);
    let mut lines: Vec<(f32, f32)> = pieces
        .iter()
        .filter(|(id, _)| id == "s")
        .map(|(_, rect)| (rect.1, rect.3))
        .collect();
    lines.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(
        lines,
        [(8.0, 70.0), (8.0, 70.0), (113.0, 50.0), (113.0, 70.0)],
        "{pieces:?}"
    );
    check_pieces(&pieces, body, &[("m", (8.0, 8.0, 60.0, 200.0))]);
}

#[test]
fn rules_run_across_the_gaps_between_the_columns_of_each_row() {
    let body = r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:200px;columns:2;column-gap:10px;column-rule:4px solid;border:2px solid"><div style="width:20px"></div><div style="width:10px;column-span:all"></div><div style="width:30px"></div></div>"#;
    let (_, mut rules) = painted(STYLE, body);
    rules.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // The first row lies along the right edge and is 10px long; the row
    // after the spanner takes the rest of the content box.
    let want = [(10.0, 106.0, 76.0, 4.0), (96.0, 106.0, 10.0, 4.0)];
    assert_eq!(rules.len(), want.len(), "{rules:?}");
    for (got, want) in rules.iter().zip(want) {
        assert!(same(*got, want), "{rules:?}");
    }
}

#[test]
fn a_rule_is_not_drawn_beside_an_empty_column() {
    let body = r#"<div style="writing-mode:vertical-lr;width:100px;height:200px;columns:2;column-gap:10px;column-fill:auto;column-rule:4px solid"><div style="width:20px"></div></div>"#;
    let (_, rules) = painted(STYLE, body);
    assert!(rules.is_empty(), "{rules:?}");
}

#[test]
fn auto_fill_without_a_block_size_takes_its_longest_column() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:400px;columns:2;column-gap:10px;column-fill:auto"><div id=a style="width:80px"></div><div id=b style="width:20px;break-before:column"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 80.0, 400.0)),
            ("a", (8.0, 8.0, 80.0, 195.0)),
            ("b", (8.0, 213.0, 20.0, 195.0)),
        ],
    );
}

#[test]
fn a_minimum_block_size_widens_the_box_around_balanced_columns() {
    check(
        r#"<div id=m style="writing-mode:vertical-rl;height:200px;min-width:300px;columns:2;column-gap:10px"><div id=a style="width:40px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 300.0, 200.0)),
            ("a", (288.0, 8.0, 20.0, 95.0)),
            ("a", (288.0, 113.0, 20.0, 95.0)),
        ],
    );
}

#[test]
fn a_maximum_block_size_limits_the_columns() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:200px;max-width:30px;columns:2;column-gap:20px"><div id=a style="width:40px"></div><div id=b style="width:40px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 30.0, 200.0)),
            ("a", (8.0, 8.0, 30.0, 90.0)),
            ("a", (8.0, 118.0, 10.0, 90.0)),
            ("b", (18.0, 118.0, 20.0, 90.0)),
            ("b", (8.0, 228.0, 20.0, 90.0)),
        ],
    );
}

#[test]
fn minimum_and_maximum_inline_sizes_limit_the_height() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:400px;max-height:200px;columns:2;column-gap:20px"><div id=a style="width:40px"></div><div id=b style="width:40px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("a", (8.0, 8.0, 40.0, 90.0)),
            ("b", (8.0, 118.0, 40.0, 90.0)),
        ],
    );
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:100px;min-height:300px;columns:3;column-gap:0"><div id=a style="width:60px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 20.0, 300.0)),
            ("a", (8.0, 8.0, 20.0, 100.0)),
            ("a", (8.0, 108.0, 20.0, 100.0)),
            ("a", (8.0, 208.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn a_measured_container_keeps_its_lines_in_their_columns() {
    // A flex line measures its item before it lays it out.
    check(
        r#"<div style="display:flex"><div id=m style="writing-mode:vertical-lr;height:100px;columns:2;column-gap:20px"><p id=p style="margin:0">xxxx xxxx xxxx xxxx</p></div></div>"#,
        &[
            ("m", (8.0, 8.0, 20.0, 100.0)),
            ("p", (8.0, 8.0, 20.0, 40.0)),
            ("p", (8.0, 68.0, 20.0, 40.0)),
        ],
    );
}

#[test]
fn a_child_with_percentage_padding_still_lays_out() {
    let body = r#"<div id=m style="writing-mode:vertical-lr;height:200px;columns:2;column-gap:20px"><div id=a style="padding-left:10%;width:40px"></div></div>"#;
    let (pieces, _) = painted(STYLE, body);
    assert!(pieces.iter().any(|(id, _)| id == "m"), "{pieces:?}");
}

#[test]
fn hidden_children_and_white_space_between_children_take_no_room() {
    check(
        "<div id=m style=\"writing-mode:vertical-lr;height:200px;columns:2;column-gap:20px\">\n  <div id=a style=\"width:40px\"></div>\n  <div style=\"display:none\"></div>\n  <div id=b style=\"width:40px\"></div>\n</div>",
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("a", (8.0, 8.0, 40.0, 90.0)),
            ("b", (8.0, 118.0, 40.0, 90.0)),
        ],
    );
}

#[test]
fn a_hidden_inline_box_leaves_the_lines_in_columns() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:100px;columns:2;column-gap:20px"><p id=p style="margin:0">xxxx <span style="display:none">yy</span>xxxx xxxx xxxx</p></div>"#,
        &[
            ("m", (8.0, 8.0, 20.0, 100.0)),
            ("p", (8.0, 8.0, 20.0, 40.0)),
            ("p", (8.0, 68.0, 20.0, 40.0)),
        ],
    );
}

#[test]
fn containers_with_other_content_keep_the_block_layout() {
    let many_spans = "<span>x</span>".repeat(300);
    for content in [
        r#"<div id=a style="width:40px"></div>text"#.to_owned(),
        r#"<p style="margin:0">xxxx <span style="padding:2px">xxxx</span></p>"#.to_owned(),
        r#"xxxx <span style="padding:2px">xxxx</span>"#.to_owned(),
        format!("<p>{many_spans}</p>"),
    ] {
        let body = format!(
            r#"<div id=m style="writing-mode:vertical-lr;height:100px;columns:2;column-gap:20px">{content}</div>"#
        );
        let (pieces, _) = painted(STYLE, &body);
        assert!(pieces.iter().any(|(id, _)| id == "m"), "{body}: {pieces:?}");
    }
}

#[test]
fn sideways_lr_columns_follow_each_other_up_the_page() {
    check(
        r#"<div id=m style="writing-mode:sideways-lr;height:200px;columns:2;column-gap:20px"><div id=a style="width:40px"></div><div id=b style="width:40px;height:50px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("a", (8.0, 118.0, 40.0, 90.0)),
            ("b", (8.0, 48.0, 40.0, 50.0)),
        ],
    );
    check(
        r#"<div id=m style="writing-mode:sideways-lr;direction:rtl;height:200px;columns:2;column-gap:20px"><div id=a style="width:40px"></div><div id=b style="width:40px;height:50px"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 40.0, 200.0)),
            ("a", (8.0, 8.0, 40.0, 90.0)),
            ("b", (8.0, 118.0, 40.0, 50.0)),
        ],
    );
}

#[test]
fn forced_breaks_after_and_before_one_boundary_break_once() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;columns:3;column-gap:0;column-fill:auto;width:100px"><div id=a style="width:20px;break-after:column"></div><div id=b style="width:20px;break-before:column"></div></div>"#,
        &[
            ("m", (8.0, 8.0, 100.0, 300.0)),
            ("a", (8.0, 8.0, 20.0, 100.0)),
            ("b", (8.0, 108.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn a_very_long_box_takes_a_bounded_number_of_columns() {
    let body = r#"<div id=m style="writing-mode:vertical-lr;width:1px;height:200px;columns:2;column-fill:auto"><div id=a style="width:1000000000px"></div></div>"#;
    let (pieces, _) = painted(STYLE, body);
    assert!(pieces.iter().any(|(id, _)| id == "m"), "{pieces:?}");
}

#[test]
fn auto_margins_share_the_room_a_child_leaves_in_its_column() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:200px;columns:2;column-gap:0;column-fill:auto"><div id=a style="width:30px;height:20px;margin-top:auto;margin-bottom:auto"></div><div id=b style="width:30px;height:20px;margin-top:auto"></div><div id=c style="width:30px;height:20px;margin-bottom:auto;margin-top:5px"></div></div>"#,
        &[
            ("a", (8.0, 48.0, 30.0, 20.0)),
            ("b", (38.0, 88.0, 30.0, 20.0)),
            ("c", (68.0, 13.0, 30.0, 20.0)),
        ],
    );
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:200px;columns:2;column-gap:0;column-fill:auto"><div id=a style="width:30px;height:20px;margin-top:auto;margin-bottom:auto"></div><div id=b style="width:30px;height:20px;margin-top:auto"></div><div id=c style="width:30px;height:120px;margin:auto"></div></div>"#,
        &[
            ("a", (78.0, 48.0, 30.0, 20.0)),
            ("b", (48.0, 88.0, 30.0, 20.0)),
            ("c", (18.0, 8.0, 30.0, 120.0)),
        ],
    );
}

#[test]
fn containers_with_an_aspect_ratio_or_cloned_decorations_keep_the_block_layout() {
    for body in [
        r#"<div id=m style="writing-mode:vertical-lr;height:200px;aspect-ratio:1;columns:2"><div id=a style="width:40px"></div></div>"#,
        r#"<div id=m style="writing-mode:vertical-lr;height:100px;columns:2"><p id=p style="margin:0;padding-left:5px;box-decoration-break:clone">xxxx xxxx xxxx xxxx</p></div>"#,
    ] {
        let (pieces, _) = painted(STYLE, body);
        assert!(pieces.iter().any(|(id, _)| id == "m"), "{body}: {pieces:?}");
    }
}

#[test]
fn margins_after_a_forced_break_are_kept() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;columns:3;column-gap:0;column-fill:auto;width:100px"><div id=a style="width:20px"></div><div id=b style="width:20px;break-before:column;margin-left:10px"></div><div id=c style="width:20px;break-after:column;margin-right:7px"></div><div id=d style="width:20px;margin-left:5px"></div></div>"#,
        &[
            ("a", (8.0, 8.0, 20.0, 100.0)),
            ("b", (18.0, 108.0, 20.0, 100.0)),
            ("c", (38.0, 108.0, 20.0, 100.0)),
            ("d", (13.0, 208.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn a_forced_break_drops_the_end_margin_before_it() {
    check(
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;columns:3;column-gap:0;column-fill:auto;width:100px"><div id=a style="width:20px;margin-right:30px"></div><div id=b style="width:20px;break-before:column;margin-left:10px"></div></div>"#,
        &[
            ("a", (8.0, 8.0, 20.0, 100.0)),
            ("b", (18.0, 108.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn percentage_insets_resolve_against_the_inline_size_of_a_vertical_parent() {
    check(
        r#"<div style="writing-mode:vertical-lr;width:400px;height:200px"><div id=m style="height:200px;columns:2;column-gap:0;padding-left:10%"><div id=a style="width:20px"></div></div></div>"#,
        &[
            ("m", (8.0, 8.0, 30.0, 200.0)),
            ("a", (28.0, 8.0, 10.0, 100.0)),
            ("a", (28.0, 108.0, 10.0, 100.0)),
        ],
    );
}

#[test]
fn own_lines_that_run_up_the_page_keep_the_block_layout() {
    for style in [
        "writing-mode:vertical-rl;direction:rtl",
        "writing-mode:sideways-lr",
    ] {
        let body = format!(
            r#"<div id=m style="{style};height:200px;columns:2;column-gap:0">xxxx xxxx xxxx xxxx</div>"#
        );
        let (pieces, _) = painted(STYLE, &body);
        assert!(pieces.iter().any(|(id, _)| id == "m"), "{body}: {pieces:?}");
    }
}

#[test]
fn avoided_breaks_between_children_and_empty_boxes_with_margins_keep_the_block_layout() {
    for body in [
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;columns:2;column-fill:auto;width:100px"><div id=a style="width:60px"></div><div id=b style="width:40px;break-after:avoid-column"></div><div id=c style="width:40px"></div></div>"#,
        r#"<div id=m style="writing-mode:vertical-lr;height:300px;columns:2;column-fill:auto;width:100px"><div id=a style="width:0;margin-left:10px;margin-right:20px"></div><div id=b style="width:20px;margin-left:30px"></div></div>"#,
    ] {
        let (pieces, _) = painted(STYLE, body);
        assert!(pieces.iter().any(|(id, _)| id == "m"), "{body}: {pieces:?}");
    }
}

#[test]
fn block_space_a_paragraph_leaves_unused_is_sliced_where_a_column_ends() {
    let column = "width:100px;height:200px;columns:2;column-gap:0;column-fill:auto";
    check(
        &format!(
            r#"<div id=m style="writing-mode:vertical-lr;{column}"><div id=p style="width:150px">x</div><div id=s style="width:20px">y</div></div>"#
        ),
        &[
            ("p", (8.0, 8.0, 100.0, 100.0)),
            ("p", (8.0, 108.0, 50.0, 100.0)),
            ("s", (58.0, 108.0, 20.0, 100.0)),
        ],
    );
    check(
        &format!(
            r#"<div id=m style="writing-mode:vertical-rl;{column}"><div id=p style="width:150px">x</div><div id=s style="width:20px">y</div></div>"#
        ),
        &[
            ("p", (8.0, 8.0, 100.0, 100.0)),
            ("p", (58.0, 108.0, 50.0, 100.0)),
            ("s", (38.0, 108.0, 20.0, 100.0)),
        ],
    );
    // The columns balance the unused space with the rest.
    check(
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:200px;columns:2;column-gap:0"><div id=p style="width:150px">x</div><div id=s style="width:20px">y</div></div>"#,
        &[
            ("p", (8.0, 8.0, 85.0, 100.0)),
            ("p", (8.0, 108.0, 65.0, 100.0)),
            ("s", (73.0, 108.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn block_end_padding_and_border_of_a_paragraph_do_not_break() {
    let column = "width:100px;height:200px;columns:2;column-gap:0;column-fill:auto";
    for (mode, pieces) in [
        (
            "vertical-lr",
            [
                ("p", (8.0, 8.0, 100.0, 100.0)),
                ("p", (8.0, 108.0, 80.0, 100.0)),
                ("s", (88.0, 108.0, 20.0, 100.0)),
            ],
        ),
        (
            "vertical-rl",
            [
                ("p", (8.0, 8.0, 100.0, 100.0)),
                ("p", (28.0, 108.0, 80.0, 100.0)),
                ("s", (8.0, 108.0, 20.0, 100.0)),
            ],
        ),
    ] {
        check(
            &format!(
                r#"<div id=m style="writing-mode:{mode};{column}"><div id=p style="width:180px;border-left:30px solid;border-right:30px solid">x</div><div id=s style="width:20px">y</div></div>"#
            ),
            &pieces,
        );
    }
    // A border that does not fit after the unused space goes to the next
    // column; one at the block start is sliced with the rest.
    check(
        &format!(
            r#"<div id=m style="writing-mode:vertical-lr;{column}"><div id=p style="width:125px;border-right:30px solid">x</div><div id=s style="width:20px">y</div></div>"#
        ),
        &[
            ("p", (8.0, 8.0, 95.0, 100.0)),
            ("p", (8.0, 108.0, 30.0, 100.0)),
            ("s", (38.0, 108.0, 20.0, 100.0)),
        ],
    );
    check(
        &format!(
            r#"<div id=m style="writing-mode:vertical-rl;{column}"><div id=p style="width:125px;border-right:30px solid">x</div><div id=s style="width:20px">y</div></div>"#
        ),
        &[
            ("p", (8.0, 8.0, 100.0, 100.0)),
            ("p", (83.0, 108.0, 25.0, 100.0)),
            ("s", (63.0, 108.0, 20.0, 100.0)),
        ],
    );
    // Padding too long to share a column with the last line takes the next
    // one, overflowing it.
    check(
        &format!(
            r#"<div id=m style="writing-mode:vertical-lr;{column}"><div id=p style="padding-right:140px">x</div><div id=s style="width:20px">y</div></div>"#
        ),
        &[
            ("p", (8.0, 8.0, 10.0, 100.0)),
            ("p", (8.0, 108.0, 140.0, 100.0)),
            ("s", (8.0, 208.0, 20.0, 100.0)),
        ],
    );
}

#[test]
fn a_float_at_the_end_takes_its_place_in_the_columns() {
    let column = "width:100px;height:200px;columns:2;column-gap:0;column-fill:auto";
    let cases: [Case; 9] = [
        (
            "vertical-lr",
            r#"<div id=a style="width:100px"></div><div id=f style="float:left;height:50px;width:100px"></div>"#,
            &[
                ("a", (8.0, 8.0, 100.0, 100.0)),
                ("f", (8.0, 108.0, 100.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:100px"></div><div id=f style="float:left;height:50px;width:100px"></div>"#,
            &[
                ("a", (8.0, 8.0, 100.0, 100.0)),
                ("f", (8.0, 108.0, 100.0, 50.0)),
            ],
        ),
        (
            "vertical-lr",
            r#"<div id=a style="width:30px"></div><div id=f style="float:left;height:50px;width:40px"></div>"#,
            &[
                ("a", (8.0, 8.0, 30.0, 100.0)),
                ("f", (38.0, 8.0, 40.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:30px"></div><div id=f style="float:left;height:50px;width:40px">x</div>"#,
            &[
                ("a", (78.0, 8.0, 30.0, 100.0)),
                ("f", (38.0, 8.0, 40.0, 50.0)),
            ],
        ),
        // Margins add up with a float's and stay apart from the line-right
        // edge.
        (
            "vertical-lr",
            r#"<div id=a style="width:30px;margin-right:10px;margin-left:10px"></div><div id=f style="float:right;height:50px;width:40px;margin:5px"></div>"#,
            &[
                ("a", (18.0, 8.0, 30.0, 100.0)),
                ("f", (63.0, 53.0, 40.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:30px;margin-right:10px;margin-left:10px"></div><div id=f style="float:right;height:50px;width:40px;margin:5px"></div>"#,
            &[
                ("a", (68.0, 8.0, 30.0, 100.0)),
                ("f", (13.0, 53.0, 40.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:30px;margin-left:20px"></div><div id=f style="float:left;height:50px;width:40px;margin-right:5px"></div>"#,
            &[
                ("a", (78.0, 8.0, 30.0, 100.0)),
                ("f", (13.0, 8.0, 40.0, 50.0)),
            ],
        ),
        // A float breaks where a column ends.
        (
            "vertical-lr",
            r#"<div id=a style="width:80px"></div><div id=f style="float:left;height:50px;width:40px"></div>"#,
            &[
                ("a", (8.0, 8.0, 80.0, 100.0)),
                ("f", (88.0, 8.0, 20.0, 50.0)),
                ("f", (8.0, 108.0, 20.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:80px"></div><div id=f style="float:left;height:50px;width:40px"></div>"#,
            &[
                ("a", (28.0, 8.0, 80.0, 100.0)),
                ("f", (8.0, 8.0, 20.0, 50.0)),
                ("f", (88.0, 108.0, 20.0, 50.0)),
            ],
        ),
    ];
    for (mode, children, expected) in cases {
        check(
            &format!(r#"<div id=m style="writing-mode:{mode};{column}">{children}</div>"#),
            expected,
        );
    }
    // Balanced columns share the float with the rest.
    check(
        r#"<div id=m style="writing-mode:vertical-rl;width:100px;height:200px;columns:2;column-gap:0"><div id=a style="width:30px"></div><div id=f style="float:left;height:50px;width:40px"></div></div>"#,
        &[
            ("a", (78.0, 8.0, 30.0, 100.0)),
            ("f", (73.0, 8.0, 5.0, 50.0)),
            ("f", (73.0, 108.0, 35.0, 50.0)),
        ],
    );
}

#[test]
fn content_after_a_float_keeps_the_block_layout() {
    for body in [
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:200px;columns:2;column-fill:auto"><div id=a style="width:30px"></div><div id=f style="float:left;height:50px;width:40px"></div><div id=g style="float:left;height:40px;width:20px"></div></div>"#,
        r#"<div id=m style="writing-mode:vertical-lr;width:100px;height:200px;columns:2;column-fill:auto"><div id=f style="float:left;width:40px"></div></div>"#,
    ] {
        let (pieces, _) = painted(STYLE, body);
        assert!(pieces.iter().any(|(id, _)| id == "m"), "{body}: {pieces:?}");
    }
}

#[test]
fn the_blocks_of_a_plain_wrapper_take_its_place_in_the_columns() {
    let column = "width:100px;height:200px;columns:2;column-gap:0;column-fill:auto";
    let cases: [Case; 8] = [
        // A float's margins add nothing to the block size of its wrapper.
        (
            "vertical-lr",
            r#"<div id=w style="background:blue"><div id=b style="width:30px"></div><div id=f style="float:left;width:40px;height:50px;margin-left:20px"></div></div>"#,
            &[
                ("w", (8.0, 8.0, 30.0, 100.0)),
                ("b", (8.0, 8.0, 30.0, 100.0)),
                ("f", (58.0, 8.0, 40.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=w style="background:blue"><div id=b style="width:30px"></div><div id=f style="float:left;width:40px;height:50px;margin-left:20px"></div></div>"#,
            &[
                ("w", (78.0, 8.0, 30.0, 100.0)),
                ("b", (78.0, 8.0, 30.0, 100.0)),
                ("f", (38.0, 8.0, 40.0, 50.0)),
            ],
        ),
        (
            "vertical-lr",
            r#"<div id=a style="width:30px"></div><div id=w style="background:blue"><div id=b style="width:50px;margin-left:10px"></div><div id=c style="width:40px">x</div></div><div id=d style="width:20px"></div>"#,
            &[
                ("a", (8.0, 8.0, 30.0, 100.0)),
                ("w", (48.0, 8.0, 60.0, 100.0)),
                ("w", (8.0, 108.0, 30.0, 100.0)),
                ("b", (48.0, 8.0, 50.0, 100.0)),
                ("d", (38.0, 108.0, 20.0, 100.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:30px"></div><div id=w style="background:blue"><div id=b style="width:50px;margin-left:10px"></div><div id=c style="width:40px">x</div></div><div id=d style="width:20px"></div>"#,
            &[
                ("a", (78.0, 8.0, 30.0, 100.0)),
                ("w", (8.0, 8.0, 70.0, 100.0)),
                ("w", (78.0, 108.0, 30.0, 100.0)),
                ("b", (28.0, 8.0, 50.0, 100.0)),
                ("d", (58.0, 108.0, 20.0, 100.0)),
            ],
        ),
        // A float in a wrapper goes on in the next column; the wrapper
        // keeps the block size of its blocks.
        (
            "vertical-lr",
            r#"<div id=w><div id=b style="width:100px"></div><div id=f style="float:left;height:50px;width:100px"></div></div>"#,
            &[
                ("b", (8.0, 8.0, 100.0, 100.0)),
                ("f", (8.0, 108.0, 100.0, 50.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=w><div id=b style="width:100px"></div><div id=f style="float:left;height:50px;width:100px"></div></div>"#,
            &[
                ("b", (8.0, 8.0, 100.0, 100.0)),
                ("f", (8.0, 108.0, 100.0, 50.0)),
            ],
        ),
        // Margins collapse through the wrapper.
        (
            "vertical-lr",
            r#"<div id=a style="width:20px;margin-right:10px"></div><div id=w style="background:blue;padding:0%;margin:0%"><div id=b style="width:30px;margin-left:15px;margin-right:5px"></div></div><div id=d style="width:20px;margin-left:8px"></div>"#,
            &[
                ("a", (8.0, 8.0, 20.0, 100.0)),
                ("w", (43.0, 8.0, 30.0, 100.0)),
                ("b", (43.0, 8.0, 30.0, 100.0)),
                ("d", (81.0, 8.0, 20.0, 100.0)),
            ],
        ),
        (
            "vertical-rl",
            r#"<div id=a style="width:20px;margin-right:10px"></div><div id=w style="background:blue;padding:0%;margin:0%"><div id=b style="width:30px;margin-left:15px;margin-right:5px"></div></div><div id=d style="width:20px;margin-left:8px"></div>"#,
            &[
                ("a", (78.0, 8.0, 20.0, 100.0)),
                ("w", (43.0, 8.0, 30.0, 100.0)),
                ("b", (43.0, 8.0, 30.0, 100.0)),
                ("d", (8.0, 8.0, 20.0, 100.0)),
            ],
        ),
    ];
    for (mode, children, expected) in cases {
        check(
            &format!(r#"<div id=m style="writing-mode:{mode};{column}">{children}</div>"#),
            expected,
        );
    }
}

#[test]
fn a_float_in_sideways_lr_stands_at_the_bottom_for_line_left() {
    let column = "width:100px;height:200px;columns:2;column-gap:0;column-fill:auto";
    for (side, y) in [("left", 168.0), ("right", 108.0)] {
        check(
            &format!(
                r#"<div id=m style="writing-mode:sideways-lr;{column}"><div id=a style="width:30px"></div><div id=f style="float:{side};height:40px;width:40px"></div></div>"#
            ),
            &[
                ("a", (8.0, 108.0, 30.0, 100.0)),
                ("f", (38.0, y, 40.0, 40.0)),
            ],
        );
    }
}

#[test]
fn wrappers_that_add_something_of_their_own_keep_the_block_layout() {
    let column = "writing-mode:vertical-rl;width:100px;height:200px;columns:2;column-fill:auto";
    for wrapper in [
        r#"<div id=w><span style="display:contents"><div style="width:50px"></div></span></div>"#,
        r#"<div id=w style="direction:rtl"><div style="width:50px;height:50px"></div></div>"#,
        r#"<div id=w style="contain:paint"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="aspect-ratio:1"><div style="width:30px"></div></div>"#,
        r#"<div id=w style="display:flow-root"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="padding-left:calc(20px - 20%)"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="padding-left:calc(20% - 20px)"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="margin-left:calc(20% - 20px)"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="width:50px;padding-left:calc(20% - 20px)"></div>"#,
        r#"<div id=w style="margin-left:5px"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="width:60px"><div style="width:50px"></div></div>"#,
        r#"<div id=w style="break-inside:avoid"><div style="width:50px"></div></div>"#,
        r#"<div id=w><div style="width:50px;column-span:all"></div></div>"#,
        r#"<div id=w><div><div style="width:50px"></div></div></div>"#,
        r#"<div id=w><div style="width:50%"></div><div style="width:10px"></div></div>"#,
        r#"<div id=w><div style="width:calc(10px + 10%)"></div><div style="width:10px"></div></div>"#,
        r#"<div id=w><div style="width:fit-content(50%)"></div><div style="width:10px"></div></div>"#,
        r#"<div id=w><div style="width:20px;min-width:50%"></div></div>"#,
        r#"<div id=w><div style="width:80px;max-width:calc(50% + 1px)"></div></div>"#,
        r#"<div id=w><div style="width:80px"></div><div style="width:20px;margin-left:-60px"></div></div>"#,
        r#"<div id=w><div style="width:80px;margin-right:-10%"></div><div style="width:20px"></div></div>"#,
        r#"<div id=w><div style="width:80px;margin-right:calc(5px - 10%)"></div></div>"#,
    ] {
        let body =
            format!(r#"<div id=m style="{column}"><div style="width:30px"></div>{wrapper}</div>"#);
        // Columns would give the wrapper the 95px inline size of a column.
        let (pieces, _) = painted(&format!("{STYLE}#w{{background:blue}}"), &body);
        assert!(
            !pieces.iter().any(|(id, rect)| id == "w" && rect.3 == 95.0),
            "{body}: {pieces:?}"
        );
    }
}
