//! A column end in the block-start border or padding of a box inside a flex
//! container that a multi-column container slices whole: the border and
//! padding are not cut, as in Chromium. The box moves to the next column,
//! and a break before the first box in flow of a block is one before the
//! block (CSS Fragmentation 3, 3.1 and 4.4).
//!
//! The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment, with a zero body margin.
//!
//! https://drafts.csswg.org/css-break-3/#possible-breaks

use raikiri_dom::PaintEvent;
use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

type Rect = [f32; 4];

/// Chromium keeps lengths in units of 1/64px, so a column height shared out
/// in thirds differs from the exact share by up to about that much.
const LAYOUT_UNIT: f32 = 1.0 / 32.0;

/// Markup, and the expected pieces of each element by `id`.
type Case<'a> = (&'a str, &'a [(&'a str, &'a [Rect])]);

/// What the painter shows of each piece of each element with an `id` in
/// `body`, on the first page of 800px by 600px: each piece cut by the clips
/// around it, as a piece of a box broken between columns paints the whole
/// box clipped to its column.
fn pieces(body: &str) -> Vec<(String, Rect)> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 10px/10px Ahem }} div {{ box-sizing: border-box; margin: 0 }}</style>{body}"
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
    let (document, cascade, _, _) = page.paint_inputs();
    let mut clips: Vec<Rect> = Vec::new();
    let mut found = Vec::new();
    for event in document.page_paint_order(cascade, page.index(), page.name()) {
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
                clips.push([x0, y0, x1, y1]);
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
                    (x0, y0) = (x0.max(clip[0]), y0.max(clip[1]));
                    (x1, y1) = (x1.min(clip[2]), y1.min(clip[3]));
                }
                if x1 > x0 && y1 > y0 {
                    found.push((id.to_owned(), [x0, y0, x1 - x0, y1 - y0]));
                }
            }
            _ => {}
        }
    }
    found
}

/// Lay out each case and check that the pieces of each `id` it lists are
/// exactly the ones listed for it.
fn check(cases: &[Case]) {
    for &(body, expected) in cases {
        let found = pieces(body);
        for &(id, want) in expected {
            let mut got: Vec<Rect> = found
                .iter()
                .filter(|(seen, _)| seen == id)
                .map(|(_, rect)| *rect)
                .collect();
            for rect in want {
                let index = got
                    .iter()
                    .position(|seen| {
                        seen.iter()
                            .zip(rect)
                            .all(|(a, b)| (a - b).abs() <= LAYOUT_UNIT)
                    })
                    .unwrap_or_else(|| {
                        panic!("#{id} has no piece {rect:?} among {got:?}, in {body}")
                    });
                got.remove(index);
            }
            assert!(got.is_empty(), "#{id} has more pieces {got:?}, in {body}");
        }
    }
}

/// A column end inside the block-start border of the innermost box, which
/// starts the item that starts the container, is a break before the
/// container: balanced columns grow until the column end falls in the
/// content of the innermost box, by the least amount a box past the end of
/// the next column reaches beyond it, as Chromium grows them.
#[test]
fn a_column_end_in_a_boxs_block_start_border_moves_the_container_when_the_box_starts_it() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:12px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 22.0, 130.0, 48.0], [150.0, 10.0, 130.0, 22.0]],
                ),
                (
                    "t",
                    &[[20.0, 32.0, 110.0, 38.0], [160.0, 10.0, 110.0, 12.0]],
                ),
                ("o", &[[30.0, 42.0, 90.0, 28.0], [170.0, 10.0, 90.0, 12.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 40.0], [150.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 30.0], [160.0, 10.0, 110.0, 20.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 20.0], [170.0, 10.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:24px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 34.0, 130.0, 36.0], [150.0, 10.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 44.0, 110.0, 26.0], [160.0, 10.0, 110.0, 24.0]],
                ),
                ("o", &[[30.0, 54.0, 90.0, 16.0], [170.0, 10.0, 90.0, 24.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:30px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 40.0, 130.0, 30.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                (
                    "t",
                    &[[20.0, 50.0, 110.0, 20.0], [160.0, 10.0, 110.0, 30.0]],
                ),
                ("o", &[[30.0, 60.0, 90.0, 10.0], [170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:32px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                (
                    "f",
                    &[[10.0, 42.0, 130.0, 38.0], [150.0, 10.0, 130.0, 32.0]],
                ),
                (
                    "t",
                    &[[20.0, 52.0, 110.0, 28.0], [160.0, 10.0, 110.0, 22.0]],
                ),
                ("o", &[[30.0, 62.0, 90.0, 18.0], [170.0, 10.0, 90.0, 22.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:40px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                (
                    "f",
                    &[[10.0, 50.0, 130.0, 30.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                (
                    "t",
                    &[[20.0, 60.0, 110.0, 20.0], [160.0, 10.0, 110.0, 30.0]],
                ),
                ("o", &[[30.0, 70.0, 90.0, 10.0], [170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
    ];
    check(cases);
}

/// Columns that fill in turn cut the container where the border fits, and
/// move it whole where the column end falls in it or right where a box in
/// flow starts below it; a break right at the content edge of a box with
/// nothing in flow inside it is allowed.
#[test]
fn columns_that_fill_in_turn_move_the_container_rather_than_cut_the_border() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 40.0], [290.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 30.0], [300.0, 10.0, 110.0, 20.0]],
                ),
                ("o", &[[170.0, 30.0, 90.0, 20.0], [310.0, 10.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:65px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 45.0], [290.0, 10.0, 130.0, 25.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 35.0], [300.0, 10.0, 110.0, 15.0]],
                ),
                ("o", &[[170.0, 30.0, 90.0, 25.0], [310.0, 10.0, 90.0, 15.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:70px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 70.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 30.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 20.0], [160.0, 10.0, 110.0, 30.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 10.0], [170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:75px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 15.0], [170.0, 10.0, 90.0, 25.0]]),
            ],
        ),
    ];
    check(cases);
}

/// Block-start padding is kept with the border, and a column flex container
/// moves the same way.
#[test]
fn block_start_padding_and_column_flex_containers_follow_the_same_rule() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:24px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:5px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 34.0, 130.0, 36.0], [150.0, 10.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 44.0, 110.0, 26.0], [160.0, 10.0, 110.0, 24.0]],
                ),
                ("o", &[[30.0, 54.0, 90.0, 16.0], [170.0, 10.0, 90.0, 24.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='padding-top:15px;border-bottom:15px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 40.0], [150.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 30.0], [160.0, 10.0, 110.0, 20.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 20.0], [170.0, 10.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:24px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='padding-top:5px;border-bottom:5px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 34.0, 130.0, 36.0], [150.0, 10.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 44.0, 110.0, 26.0], [160.0, 10.0, 110.0, 24.0]],
                ),
                ("o", &[[30.0, 54.0, 90.0, 16.0], [170.0, 10.0, 90.0, 24.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:20px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:15px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 40.0], [150.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 30.0], [160.0, 10.0, 110.0, 30.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 20.0], [170.0, 10.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:24px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:15px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 34.0, 130.0, 36.0], [150.0, 10.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 44.0, 110.0, 26.0], [160.0, 10.0, 110.0, 34.0]],
                ),
                ("o", &[[30.0, 54.0, 90.0, 16.0], [170.0, 10.0, 90.0, 24.0]]),
            ],
        ),
    ];
    check(cases);
}

/// A box below the first one in its block moves alone to the next column,
/// and the item holding it grows only where its flex line can: the single
/// line of a container with a length for its block size keeps its size, so
/// the moved box overflows the stretched item.
#[test]
fn a_box_below_another_moves_alone_and_a_fixed_line_does_not_grow() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:2px'></div><div id=o style='border:6px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 25.0], [150.0, 10.0, 130.0, 45.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 15.0], [160.0, 10.0, 110.0, 35.0]],
                ),
                ("x", &[[30.0, 50.0, 90.0, 2.0]]),
                ("o", &[[170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:4px'></div><div id=o style='border:10px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 25.0], [150.0, 10.0, 130.0, 45.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 15.0], [160.0, 10.0, 110.0, 35.0]],
                ),
                ("x", &[[30.0, 50.0, 90.0, 4.0]]),
                ("o", &[[170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:2px'></div><div id=o style='border:6px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 40.0], [290.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 30.0], [300.0, 10.0, 110.0, 20.0]],
                ),
                ("x", &[[170.0, 30.0, 90.0, 2.0]]),
                ("o", &[[170.0, 32.0, 90.0, 18.0], [310.0, 10.0, 90.0, 12.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:63px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:2px'></div><div id=o style='border:10px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 63.0]]),
                (
                    "f",
                    &[
                        [10.0, 30.0, 130.0, 23.0],
                        [150.0, 10.0, 130.0, 37.0],
                        [290.0, 10.0, 130.0, 10.0],
                    ],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 13.0], [160.0, 10.0, 110.0, 37.0]],
                ),
                ("x", &[[30.0, 50.0, 90.0, 2.0]]),
                ("o", &[[170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:67px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:4px'></div><div id=o style='border:6px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 67.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 27.0], [150.0, 10.0, 130.0, 43.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 17.0], [160.0, 10.0, 110.0, 33.0]],
                ),
                ("x", &[[30.0, 50.0, 90.0, 4.0]]),
                ("o", &[[170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:72px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:4px'></div><div id=o style='border:10px solid orange;height:30px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 72.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 32.0], [150.0, 10.0, 130.0, 38.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 22.0], [160.0, 10.0, 110.0, 28.0]],
                ),
                ("x", &[[30.0, 50.0, 90.0, 4.0]]),
                ("o", &[[170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
    ];
    check(cases);
}

/// Other nestings of boxes with block-start borders and padding, in row and
/// column flex containers, in two or three columns.
#[test]
fn nested_boxes_with_block_start_edges_match_chromium() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:33px'></div><div id=f style='display:flex;width:130px;border:0px solid black'><div id=b13_0 style='border:10px solid teal;padding-top:5px;'><div id=b13_00 style='border:0px solid teal;padding-top:5px;'><div id=b13_000 style='border:10px solid teal;padding-top:5px;height:30px;'></div></div></div></div><div id=z style='height:12px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[103.33, 10.0, 130.0, 40.0], [196.67, 10.0, 130.0, 20.0]],
                ),
                (
                    "b13_0",
                    &[[103.33, 10.0, 40.0, 40.0], [196.67, 10.0, 40.0, 20.0]],
                ),
                (
                    "b13_00",
                    &[[113.33, 25.0, 20.0, 25.0], [206.67, 10.0, 20.0, 10.0]],
                ),
                (
                    "b13_000",
                    &[[113.33, 30.0, 20.0, 20.0], [206.67, 10.0, 20.0, 10.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:25px'></div><div id=f style='display:flex;width:130px;border:10px solid black'><div id=b18_0 style='border:10px solid teal;padding-top:5px;'><div id=b18_00 style='border:0px solid teal;padding-top:5px;'><div id=b18_000 style='border:0px solid teal;padding-top:0px;height:40px;'></div><div id=b18_001 style='border:0px solid teal;padding-top:5px;height:40px;'></div></div></div><div id=b18_1 style='border:0px solid teal;padding-top:5px;'><div id=b18_10 style='border:0px solid teal;padding-top:5px;height:15px;'></div><div id=b18_11 style='border:0px solid teal;padding-top:0px;height:20px;'></div></div></div><div id=z style='height:0px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[
                        [103.33, 10.0, 130.0, 40.0],
                        [196.67, 10.0, 130.0, 40.0],
                        [290.0, 10.0, 130.0, 40.0],
                        [383.33, 10.0, 130.0, 10.0],
                    ],
                ),
                (
                    "b18_0",
                    &[
                        [113.33, 20.0, 20.0, 30.0],
                        [206.67, 10.0, 20.0, 40.0],
                        [300.0, 10.0, 20.0, 40.0],
                    ],
                ),
                ("b18_00", &[]),
                ("b18_000", &[]),
                ("b18_001", &[]),
                ("b18_1", &[]),
                ("b18_10", &[]),
                ("b18_11", &[]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:75px;'><div id=a style='height:33px'></div><div id=f style='display:flex;width:130px;height:90px;border:10px solid black'><div id=b28_0 style='border:4px solid teal;padding-top:5px;'><div id=b28_00 style='border:10px solid teal;padding-top:0px;height:30px;'><div id=b28_000 style='border:0px solid teal;padding-top:5px;height:15px;'></div></div><div id=b28_01 style='border:10px solid teal;padding-top:5px;height:20px;'><div id=b28_010 style='border:0px solid teal;padding-top:0px;height:15px;'></div></div></div></div><div id=z style='height:0px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 55.0], [290.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "b28_0",
                    &[[160.0, 20.0, 28.0, 45.0], [300.0, 10.0, 28.0, 25.0]],
                ),
                ("b28_00", &[[164.0, 29.0, 20.0, 30.0]]),
                ("b28_000", &[]),
                ("b28_01", &[[304.0, 10.0, 20.0, 25.0]]),
                ("b28_010", &[]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:0px'></div><div id=f style='display:flex;align-items:start;width:130px;height:90px;border:0px solid black'><div id=b47_0 style='border:4px solid teal;padding-top:0px;height:30px;'><div id=b47_00 style='border:0px solid teal;padding-top:0px;height:30px;'><div id=b47_000 style='border:0px solid teal;padding-top:5px;height:15px;'></div></div><div id=b47_01 style='border:10px solid teal;padding-top:0px;height:30px;'></div></div></div><div id=z style='height:12px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[
                        [10.0, 10.0, 130.0, 40.0],
                        [103.33, 10.0, 130.0, 40.0],
                        [196.67, 10.0, 130.0, 10.0],
                    ],
                ),
                ("b47_0", &[[10.0, 10.0, 28.0, 30.0]]),
                ("b47_00", &[[14.0, 14.0, 20.0, 30.0]]),
                ("b47_000", &[[14.0, 14.0, 20.0, 15.0]]),
                ("b47_01", &[[107.33, 10.0, 20.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:33px'></div><div id=f style='display:flex;align-items:start;width:130px;height:90px;border:0px solid black'><div id=b54_0 style='border:4px solid teal;padding-top:0px;height:30px;'><div id=b54_00 style='border:0px solid teal;padding-top:0px;'><div id=b54_000 style='border:4px solid teal;padding-top:5px;height:60px;'></div></div></div></div><div id=z style='height:12px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[
                        [150.0, 10.0, 130.0, 40.0],
                        [290.0, 10.0, 130.0, 40.0],
                        [430.0, 10.0, 130.0, 10.0],
                    ],
                ),
                ("b54_0", &[[150.0, 10.0, 16.0, 30.0]]),
                (
                    "b54_00",
                    &[[154.0, 14.0, 8.0, 36.0], [294.0, 10.0, 8.0, 24.0]],
                ),
                (
                    "b54_000",
                    &[[154.0, 14.0, 8.0, 36.0], [294.0, 10.0, 8.0, 24.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:33px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=b73_0 style='border:4px solid teal;padding-top:0px;height:30px;'><div id=b73_00 style='border:0px solid teal;padding-top:5px;height:30px;'></div></div></div><div id=z style='height:0px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                (
                    "f",
                    &[[10.0, 43.0, 130.0, 37.0], [150.0, 10.0, 130.0, 33.0]],
                ),
                ("b73_0", &[[20.0, 53.0, 8.0, 27.0], [160.0, 10.0, 8.0, 3.0]]),
                ("b73_00", &[]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:75px;'><div id=a style='height:17px'></div><div id=f style='display:flex;align-items:start;width:130px;height:70px;border:10px solid black'><div id=b98_0 style='border:4px solid teal;padding-top:0px;'><div id=b98_00 style='border:0px solid teal;padding-top:0px;'><div id=b98_000 style='border:0px solid teal;padding-top:0px;height:20px;'></div></div><div id=b98_01 style='border:4px solid teal;padding-top:5px;'><div id=b98_010 style='border:4px solid teal;padding-top:0px;height:15px;'></div></div></div></div><div id=z style='height:12px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "f",
                    &[[10.0, 27.0, 130.0, 38.0], [103.33, 10.0, 130.0, 32.0]],
                ),
                (
                    "b98_0",
                    &[[20.0, 37.0, 24.0, 28.0], [113.33, 10.0, 24.0, 32.0]],
                ),
                ("b98_00", &[[24.0, 41.0, 16.0, 20.0]]),
                ("b98_000", &[[24.0, 41.0, 16.0, 20.0]]),
                ("b98_01", &[[117.33, 10.0, 16.0, 28.0]]),
                ("b98_010", &[[121.33, 19.0, 8.0, 15.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:75px;'><div id=a style='height:10px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:90px;border:10px solid black'><div id=b111_0 style='border:4px solid teal;padding-top:0px;'><div id=b111_00 style='border:0px solid teal;padding-top:0px;'><div id=b111_000 style='border:10px solid teal;padding-top:5px;height:15px;'></div></div></div><div id=b111_1 style='border:4px solid teal;padding-top:5px;height:30px;'><div id=b111_10 style='border:0px solid teal;padding-top:0px;height:15px;'></div></div></div><div id=z style='height:0px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "f",
                    &[[10.0, 20.0, 130.0, 45.0], [150.0, 10.0, 130.0, 45.0]],
                ),
                ("b111_0", &[[20.0, 30.0, 110.0, 33.0]]),
                ("b111_00", &[[24.0, 34.0, 102.0, 25.0]]),
                ("b111_000", &[[24.0, 34.0, 102.0, 25.0]]),
                ("b111_1", &[[160.0, 10.0, 110.0, 30.0]]),
                ("b111_10", &[[164.0, 19.0, 102.0, 15.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:75px;'><div id=a style='height:10px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=b127_0 style='border:10px solid teal;padding-top:0px;height:60px;'></div><div id=b127_1 style='border:0px solid teal;padding-top:0px;'><div id=b127_10 style='border:0px solid teal;padding-top:0px;'><div id=b127_100 style='border:10px solid teal;padding-top:0px;height:15px;'></div></div><div id=b127_11 style='border:10px solid teal;padding-top:0px;height:40px;'><div id=b127_110 style='border:10px solid teal;padding-top:0px;height:15px;'></div></div></div></div><div id=z style='height:12px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "f",
                    &[[10.0, 20.0, 130.0, 45.0], [150.0, 10.0, 130.0, 25.0]],
                ),
                (
                    "b127_0",
                    &[[20.0, 30.0, 20.0, 35.0], [160.0, 10.0, 20.0, 25.0]],
                ),
                (
                    "b127_1",
                    &[[40.0, 30.0, 40.0, 35.0], [180.0, 10.0, 40.0, 15.0]],
                ),
                ("b127_10", &[[40.0, 30.0, 40.0, 20.0]]),
                ("b127_100", &[[40.0, 30.0, 40.0, 20.0]]),
                ("b127_11", &[[180.0, 10.0, 40.0, 40.0]]),
                ("b127_110", &[[190.0, 20.0, 20.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;'><div id=a style='height:33px'></div><div id=f style='display:flex;width:130px;border:10px solid black'><div id=b133_0 style='border:10px solid teal;padding-top:0px;'><div id=b133_00 style='border:0px solid teal;padding-top:5px;'><div id=b133_000 style='border:0px solid teal;padding-top:5px;height:15px;'></div><div id=b133_001 style='border:4px solid teal;padding-top:0px;height:15px;'></div></div></div></div><div id=z style='height:0px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 85.0]]),
                (
                    "f",
                    &[[10.0, 43.0, 130.0, 32.0], [150.0, 10.0, 130.0, 43.0]],
                ),
                (
                    "b133_0",
                    &[[20.0, 53.0, 28.0, 22.0], [160.0, 10.0, 28.0, 33.0]],
                ),
                (
                    "b133_00",
                    &[[30.0, 63.0, 8.0, 12.0], [170.0, 10.0, 8.0, 23.0]],
                ),
                (
                    "b133_000",
                    &[[30.0, 68.0, 8.0, 7.0], [170.0, 10.0, 8.0, 8.0]],
                ),
                ("b133_001", &[[170.0, 18.0, 8.0, 15.0]]),
            ],
        ),
    ];
    check(cases);
}

/// The line of a container that wraps its items grows with a box that moves
/// in one of them, even with a length for the block size of the container,
/// and a box whose first box in flow starts below its content edge by a
/// margin may break at that edge.
#[test]
fn a_wrapping_line_grows_and_a_margin_below_the_content_edge_allows_a_break() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:65px'><div id=a style='height:20px'></div><div id=f style='display:flex;flex-wrap:wrap;align-content:flex-start;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:3px'></div><div id=o style='border:10px solid orange;height:20px'></div></div><div id=u style='flex:1;border:5px solid blue'></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 25.0], [150.0, 10.0, 130.0, 45.0]],
                ),
                ("t", &[[20.0, 40.0, 60.0, 15.0], [160.0, 10.0, 60.0, 30.0]]),
                ("x", &[[30.0, 50.0, 40.0, 3.0]]),
                ("o", &[[170.0, 10.0, 40.0, 20.0]]),
                ("u", &[[80.0, 40.0, 50.0, 15.0], [220.0, 10.0, 50.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:70px'><div id=a style='height:20px'></div><div id=f style='display:flex;flex-wrap:wrap;align-content:flex-start;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:3px'></div><div id=o style='border:10px solid orange;height:20px'></div></div><div id=u style='flex:1;border:5px solid blue'></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 70.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 30.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                ("t", &[[20.0, 40.0, 60.0, 20.0], [160.0, 10.0, 60.0, 30.0]]),
                ("x", &[[30.0, 50.0, 40.0, 3.0]]),
                ("o", &[[170.0, 10.0, 40.0, 20.0]]),
                ("u", &[[80.0, 40.0, 50.0, 20.0], [220.0, 10.0, 50.0, 30.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:65px'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=x style='height:3px'></div><div id=o style='border:10px solid orange;height:20px'></div></div><div id=u style='flex:1;border:5px solid blue'></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 25.0], [150.0, 10.0, 130.0, 45.0]],
                ),
                ("t", &[[20.0, 40.0, 60.0, 15.0], [160.0, 10.0, 60.0, 35.0]]),
                ("x", &[[30.0, 50.0, 40.0, 3.0]]),
                ("o", &[[170.0, 10.0, 40.0, 20.0]]),
                ("u", &[[80.0, 40.0, 50.0, 15.0], [220.0, 10.0, 50.0, 35.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:60px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='margin-top:6px;border:5px solid orange;height:20px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 40.0], [290.0, 10.0, 130.0, 20.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 30.0], [300.0, 10.0, 110.0, 10.0]],
                ),
                ("o", &[[170.0, 36.0, 90.0, 14.0], [310.0, 10.0, 90.0, 6.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:60px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='margin-top:20px;border:5px solid orange;height:20px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 40.0], [290.0, 10.0, 130.0, 20.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 30.0], [300.0, 10.0, 110.0, 10.0]],
                ),
                ("o", &[[310.0, 10.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:60px;'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='margin-top:20px;border:5px solid orange;height:20px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                (
                    "f",
                    &[[150.0, 10.0, 130.0, 40.0], [290.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[160.0, 20.0, 110.0, 30.0], [300.0, 10.0, 110.0, 20.0]],
                ),
                ("o", &[[310.0, 10.0, 90.0, 20.0]]),
            ],
        ),
    ];
    check(cases);
}

/// A column end in the starting edges of the container among spanners moves
/// it to the next column too, and balanced columns grow by the least amount
/// a box past the end of the last column reaches beyond it. The margin above
/// the first box in a block may take a column end.
#[test]
fn a_column_end_in_the_starting_edges_moves_the_container_beside_spanners() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:12px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div><div id=s style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("a", &[[10.0, 10.0, 140.0, 12.0]]),
                (
                    "f",
                    &[[10.0, 22.0, 130.0, 48.0], [150.0, 10.0, 130.0, 22.0]],
                ),
                (
                    "t",
                    &[[20.0, 32.0, 110.0, 38.0], [160.0, 10.0, 110.0, 12.0]],
                ),
                ("o", &[[30.0, 42.0, 90.0, 28.0], [170.0, 10.0, 90.0, 12.0]]),
                ("s", &[[10.0, 70.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=s style='column-span:all;height:10px'></div><div id=a style='height:12px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("s", &[[10.0, 10.0, 280.0, 10.0]]),
                ("a", &[[10.0, 20.0, 140.0, 12.0]]),
                (
                    "f",
                    &[[10.0, 32.0, 130.0, 48.0], [150.0, 20.0, 130.0, 22.0]],
                ),
                (
                    "t",
                    &[[20.0, 42.0, 110.0, 38.0], [160.0, 20.0, 110.0, 12.0]],
                ),
                ("o", &[[30.0, 52.0, 90.0, 28.0], [170.0, 20.0, 90.0, 12.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div><div id=s style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 40.0], [150.0, 10.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[20.0, 40.0, 110.0, 30.0], [160.0, 10.0, 110.0, 20.0]],
                ),
                ("o", &[[30.0, 50.0, 90.0, 20.0], [170.0, 10.0, 90.0, 20.0]]),
                ("s", &[[10.0, 70.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=s style='column-span:all;height:10px'></div><div id=a style='height:20px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("s", &[[10.0, 10.0, 280.0, 10.0]]),
                ("a", &[[10.0, 20.0, 140.0, 20.0]]),
                (
                    "f",
                    &[[10.0, 40.0, 130.0, 40.0], [150.0, 20.0, 130.0, 30.0]],
                ),
                (
                    "t",
                    &[[20.0, 50.0, 110.0, 30.0], [160.0, 20.0, 110.0, 20.0]],
                ),
                ("o", &[[30.0, 60.0, 90.0, 20.0], [170.0, 20.0, 90.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:24px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div><div id=s style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("a", &[[10.0, 10.0, 140.0, 24.0]]),
                (
                    "f",
                    &[[10.0, 34.0, 130.0, 36.0], [150.0, 10.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 44.0, 110.0, 26.0], [160.0, 10.0, 110.0, 24.0]],
                ),
                ("o", &[[30.0, 54.0, 90.0, 16.0], [170.0, 10.0, 90.0, 24.0]]),
                ("s", &[[10.0, 70.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=s style='column-span:all;height:10px'></div><div id=a style='height:24px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("s", &[[10.0, 10.0, 280.0, 10.0]]),
                ("a", &[[10.0, 20.0, 140.0, 24.0]]),
                (
                    "f",
                    &[[10.0, 44.0, 130.0, 36.0], [150.0, 20.0, 130.0, 34.0]],
                ),
                (
                    "t",
                    &[[20.0, 54.0, 110.0, 26.0], [160.0, 20.0, 110.0, 24.0]],
                ),
                ("o", &[[30.0, 64.0, 90.0, 16.0], [170.0, 20.0, 90.0, 24.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:32px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div><div id=s style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 32.0]]),
                (
                    "f",
                    &[[10.0, 42.0, 130.0, 38.0], [150.0, 10.0, 130.0, 32.0]],
                ),
                (
                    "t",
                    &[[20.0, 52.0, 110.0, 28.0], [160.0, 10.0, 110.0, 22.0]],
                ),
                ("o", &[[30.0, 62.0, 90.0, 18.0], [170.0, 10.0, 90.0, 22.0]]),
                ("s", &[[10.0, 80.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=s style='column-span:all;height:10px'></div><div id=a style='height:32px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=t style='flex:1;border:10px solid teal'><div id=o style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("s", &[[10.0, 10.0, 280.0, 10.0]]),
                ("a", &[[10.0, 20.0, 140.0, 32.0]]),
                (
                    "f",
                    &[[10.0, 52.0, 130.0, 38.0], [150.0, 20.0, 130.0, 32.0]],
                ),
                (
                    "t",
                    &[[20.0, 62.0, 110.0, 28.0], [160.0, 20.0, 110.0, 22.0]],
                ),
                ("o", &[[30.0, 72.0, 90.0, 18.0], [170.0, 20.0, 90.0, 22.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:47px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:120px;border:4px solid black;padding:6px'><div id=t style='flex:1;margin-top:7px;border:0px solid teal;padding:0px'><div id=o style='border:0px solid orange;height:40px'></div></div></div><div id=s style='column-span:all;height:10px'></div><div id=z style='height:15px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 92.0]]),
                ("a", &[[10.0, 10.0, 93.33, 47.0]]),
                (
                    "f",
                    &[
                        [10.0, 57.0, 130.0, 10.0],
                        [103.33, 10.0, 130.0, 57.0],
                        [196.67, 10.0, 130.0, 53.0],
                    ],
                ),
                (
                    "t",
                    &[[113.33, 17.0, 110.0, 50.0], [206.67, 10.0, 110.0, 43.0]],
                ),
                ("o", &[[113.33, 17.0, 110.0, 40.0]]),
                ("s", &[[10.0, 67.0, 280.0, 10.0]]),
                (
                    "z",
                    &[
                        [10.0, 77.0, 93.33, 5.0],
                        [103.33, 77.0, 93.33, 5.0],
                        [196.67, 77.0, 93.33, 5.0],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:47px'></div><div id=f style='display:flex;width:130px;min-height:50px;border:10px solid black;padding:0px'><div id=t style='flex:1;border:5px solid teal;padding:8px'><div id=o style='border:10px solid orange;height:20px'></div></div></div><div id=s style='column-span:all;height:10px'></div><div id=z style='height:15px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 103.5]]),
                ("a", &[[10.0, 10.0, 140.0, 47.0]]),
                ("f", &[[150.0, 10.0, 130.0, 66.0]]),
                ("t", &[[160.0, 20.0, 110.0, 46.0]]),
                ("o", &[[173.0, 33.0, 84.0, 20.0]]),
                ("s", &[[10.0, 76.0, 280.0, 10.0]]),
                ("z", &[[10.0, 86.0, 140.0, 7.5], [150.0, 86.0, 140.0, 7.5]]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple'><div id=sb style='column-span:all;height:8px'></div><div id=a style='height:12px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:70px;border:0px solid black;padding:12px'><div id=t style='flex:1;margin-top:7px;border:0px solid teal;padding:0px'><div id=o style='border:6px solid orange;height:20px'></div></div></div><div id=s style='column-span:all;height:10px'></div><div id=z style='height:15px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 70.34]]),
                ("sb", &[[10.0, 10.0, 280.0, 8.0]]),
                ("a", &[[10.0, 18.0, 93.33, 12.0]]),
                (
                    "f",
                    &[
                        [10.0, 30.0, 130.0, 15.34],
                        [103.33, 18.0, 130.0, 27.34],
                        [196.67, 18.0, 130.0, 27.31],
                    ],
                ),
                (
                    "t",
                    &[[115.33, 21.66, 106.0, 23.69], [208.67, 18.0, 106.0, 15.31]],
                ),
                ("o", &[[115.33, 21.66, 106.0, 20.0]]),
                ("s", &[[10.0, 45.34, 280.0, 10.0]]),
                (
                    "z",
                    &[
                        [10.0, 55.34, 93.33, 5.0],
                        [103.33, 55.34, 93.33, 5.0],
                        [196.67, 55.34, 93.33, 5.0],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:47px'></div><div id=f style='display:flex;flex-direction:column;width:130px;height:120px;border:10px solid black;padding:6px'><div id=t style='flex:1;margin-top:7px;border:5px solid teal;padding:8px'><div id=o style='border:0px solid orange;height:60px'></div></div></div><div id=b style='height:25px'></div><div id=s style='column-span:all;height:10px'></div><div id=z style='height:15px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 99.0]]),
                ("a", &[[10.0, 10.0, 93.33, 47.0]]),
                (
                    "f",
                    &[
                        [10.0, 57.0, 130.0, 17.0],
                        [103.33, 10.0, 130.0, 64.0],
                        [196.67, 10.0, 130.0, 39.0],
                    ],
                ),
                (
                    "t",
                    &[[119.33, 16.0, 98.0, 58.0], [212.67, 10.0, 98.0, 28.0]],
                ),
                (
                    "o",
                    &[[132.33, 29.0, 72.0, 45.0], [225.67, 10.0, 72.0, 15.0]],
                ),
                ("b", &[[196.67, 49.0, 93.33, 25.0]]),
                ("s", &[[10.0, 74.0, 280.0, 10.0]]),
                (
                    "z",
                    &[
                        [10.0, 84.0, 93.33, 5.0],
                        [103.33, 84.0, 93.33, 5.0],
                        [196.67, 84.0, 93.33, 5.0],
                    ],
                ),
            ],
        ),
    ];
    check(cases);
}
