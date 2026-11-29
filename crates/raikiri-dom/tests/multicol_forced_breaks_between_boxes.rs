//! Forced column breaks around boxes that hold no lines in a multi-column
//! container: a `break-before: column` or `break-after: column` on an empty
//! block, beside flex containers and plain sized blocks, starts the next
//! column there, in columns of a set height as well as in columns that
//! balance (CSS Fragmentation 3, 3.1 and 5.2; CSS Multi-column 1, 7).
//!
//! The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment, with a zero body margin, clipped to
//! the container: here, what the painter shows of each piece of the border
//! box of an element with an `id`, cut by the clips around it.
//!
//! https://drafts.csswg.org/css-break-3/#forced-breaks
//! https://drafts.csswg.org/css-multicol-1/#cf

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

/// A box with nothing rendered inside it that forces a column break before or
/// after itself starts the next column, or ends its own, in columns of a set
/// height: after a flex container or a plain block, at the start of the
/// columns, through as many columns as the breaks need, with the margins
/// at the break truncated, and after a box that a column end cuts.
#[test]
fn a_forced_break_before_or_after_a_box_with_no_lines_starts_the_next_column() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=a style='break-before:column;height:20px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
                ("a", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='width:130px;height:70px;border:10px solid black'></div><div id=a style='break-before:column;height:20px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("a", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;break-after:column'></div><div id=b style='height:20px;background:blue;'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;break-before:column'></div><div id=b style='height:20px;background:blue;'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[10.0, 30.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;'></div><div id=b style='height:20px;background:blue;break-before:column'></div><div id=c style='height:20px;background:blue;break-before:column'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[150.0, 10.0, 140.0, 20.0]]),
                ("c", &[[290.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;margin-bottom:15px'></div><div id=b style='height:20px;background:blue;break-before:column;margin-top:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[150.0, 20.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=a style='height:20px;background:blue;break-after:column'></div><div id=b style='height:20px;background:blue;'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
                (
                    "a",
                    &[[10.0, 80.0, 140.0, 10.0], [150.0, 10.0, 140.0, 10.0]],
                ),
                ("b", &[[290.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:120px;background:blue;'></div><div id=b style='height:20px;background:blue;break-before:column'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                (
                    "a",
                    &[[10.0, 10.0, 140.0, 80.0], [150.0, 10.0, 140.0, 40.0]],
                ),
                ("b", &[[290.0, 10.0, 140.0, 20.0]]),
            ],
        ),
    ];
    check(cases);
}

/// Columns that balance honour the same breaks, and a flex container's own
/// forced breaks keep working beside them.
#[test]
fn forced_breaks_between_boxes_with_no_lines_also_hold_in_columns_that_balance() {
    let cases: &[Case] = &[
        // More forced breaks than columns: the last box goes to a column of
        // its own past the second, and the columns take its height.
        (
            "<div id=o style='width:100px;height:100px'><div id=mc style='columns:2;column-gap:0'><div id=a style='break-before:column;height:20px'></div><div id=b style='break-before:column;height:40px'></div><div id=c style='break-before:column;height:100px'></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 100.0, 100.0]]),
                ("a", &[[0.0, 0.0, 50.0, 20.0]]),
                ("b", &[[50.0, 0.0, 50.0, 40.0]]),
                ("c", &[[100.0, 0.0, 50.0, 100.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=a style='break-before:column;height:20px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 90.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
                ("a", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:450px;border:10px solid purple'><div id=a style='height:20px;background:blue;'></div><div id=b style='height:20px;background:blue;break-before:column'></div><div id=c style='height:20px;background:blue;break-before:column'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 450.0, 40.0]]),
                ("a", &[[10.0, 10.0, 143.33, 20.0]]),
                ("b", &[[153.33, 10.0, 143.33, 20.0]]),
                ("c", &[[296.67, 10.0, 143.33, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:50px;background:blue;'></div><div id=b style='height:100px;background:blue;break-before:column'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 120.0]]),
                ("a", &[[10.0, 10.0, 140.0, 50.0]]),
                ("b", &[[150.0, 10.0, 140.0, 100.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;break-after:column;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=a style='height:20px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
                ("a", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=f2 style='display:flex;break-before:column;width:130px;height:70px;border:10px solid black'><div id=i2 style='flex:1;border:10px solid teal'><div id=g2 style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
                ("f2", &[[150.0, 10.0, 130.0, 70.0]]),
                ("i2", &[[160.0, 20.0, 110.0, 50.0]]),
                ("g2", &[[170.0, 30.0, 90.0, 40.0]]),
            ],
        ),
    ];
    check(cases);
}

/// A page break value does not break the columns, a box that avoids a break
/// before itself is still cut at the column end like any other, and a forced
/// break inside a wrapper breaks the columns where it is.
#[test]
fn breaks_that_do_not_force_a_column_break_leave_the_boxes_in_their_column() {
    let cases: &[Case] = &[
        // A forced break before the first box has nothing to break from,
        // so columns of an auto height still stack their boxes in one.
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;border:10px solid purple'><div id=a style='break-before:column;height:20px'></div><div id=b style='height:20px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[10.0, 30.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;border:10px solid purple'><div id=a style='break-before:column;height:20px'></div><div id=b style='height:20px;break-before:column'></div><div id=c style='height:20px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 60.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[150.0, 10.0, 140.0, 20.0]]),
                ("c", &[[150.0, 30.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;'></div><div id=b style='height:20px;background:blue;break-before:page'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("b", &[[10.0, 30.0, 140.0, 20.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:70px;background:blue;'></div><div id=b style='height:20px;background:blue;break-before:avoid'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 70.0]]),
                (
                    "b",
                    &[[10.0, 80.0, 140.0, 10.0], [150.0, 10.0, 140.0, 10.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=a style='height:20px;background:blue;'></div><div id=w><div id=b style='height:20px;background:red;break-before:column'></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 20.0]]),
                ("w", &[[150.0, 10.0, 140.0, 20.0]]),
                ("b", &[[150.0, 10.0, 140.0, 20.0]]),
            ],
        ),
    ];
    check(cases);
}
