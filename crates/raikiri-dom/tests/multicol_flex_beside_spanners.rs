//! Flex and grid containers with no lines in the columns between spanners:
//! a column end cuts them wherever it falls, as it does a box with nothing
//! inside it, and each piece shows the whole box moved up and clipped to
//! its column (CSS Multi-column 1, 6; CSS Fragmentation 3, 4.4).
//!
//! The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment, with a zero body margin, clipped to
//! the container: here, what the painter shows of each piece of the border
//! box of an element with an `id`, cut by the clips around it.
//!
//! https://drafts.csswg.org/css-multicol-1/#column-span
//! https://drafts.csswg.org/css-break-3/#breaking-rules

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

/// A flex container before a spanner is cut where the balanced columns
/// before the spanner end, under either fill and with a height or without,
/// and so is one after it, before the end of the container.
#[test]
fn a_flex_container_before_a_spanner_is_cut_where_its_balanced_columns_end() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:100px'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("g", &[[30.0, 30.0, 90.0, 15.0], [170.0, 10.0, 90.0, 25.0]]),
                ("h", &[[10.0, 45.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=h style='column-span:all;height:10px'></div><div id=z style='height:30px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 80.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("g", &[[30.0, 30.0, 90.0, 15.0], [170.0, 10.0, 90.0, 25.0]]),
                ("h", &[[10.0, 45.0, 280.0, 10.0]]),
                (
                    "z",
                    &[[10.0, 55.0, 140.0, 15.0], [150.0, 55.0, 140.0, 15.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;height:200px'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 200.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("g", &[[30.0, 30.0, 90.0, 15.0], [170.0, 10.0, 90.0, 25.0]]),
                ("h", &[[10.0, 45.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:20px'></div><div id=h style='column-span:all;height:10px'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 75.0]]),
                (
                    "a",
                    &[[10.0, 10.0, 140.0, 10.0], [150.0, 10.0, 140.0, 10.0]],
                ),
                ("h", &[[10.0, 20.0, 280.0, 10.0]]),
                (
                    "f",
                    &[[10.0, 30.0, 130.0, 35.0], [150.0, 30.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 40.0, 110.0, 25.0], [160.0, 30.0, 110.0, 25.0]],
                ),
                ("g", &[[30.0, 50.0, 90.0, 15.0], [170.0, 30.0, 90.0, 25.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div><div id=h style='column-span:all;height:10px'></div><div id=f2 style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i2 style='flex:1;border:10px solid teal'><div id=g2 style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("g", &[[30.0, 30.0, 90.0, 15.0], [170.0, 10.0, 90.0, 25.0]]),
                ("h", &[[10.0, 45.0, 280.0, 10.0]]),
                (
                    "f2",
                    &[[10.0, 55.0, 130.0, 35.0], [150.0, 55.0, 130.0, 35.0]],
                ),
                (
                    "i2",
                    &[[20.0, 65.0, 110.0, 25.0], [160.0, 55.0, 110.0, 25.0]],
                ),
                ("g2", &[[30.0, 75.0, 90.0, 15.0], [170.0, 55.0, 90.0, 25.0]]),
            ],
        ),
    ];
    check(cases);
}

/// A grid container, a column flex container, a row whose items differ in
/// height and one that avoids breaks inside it where it fits are cut the
/// same way, and one taller than columns with a height goes on in the next.
#[test]
fn other_containers_with_no_lines_are_cut_beside_a_spanner_too() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:grid;width:130px;height:70px;border:10px solid black'><div id=i style='border:10px solid teal'></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 65.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 35.0], [150.0, 10.0, 130.0, 35.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 25.0], [160.0, 10.0, 110.0, 25.0]],
                ),
                ("h", &[[10.0, 45.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;flex-direction:column;width:130px;border:10px solid black'><div id=i style='height:30px;background:teal'></div><div id=j style='height:30px;background:blue'></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 70.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 40.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                ("i", &[[20.0, 20.0, 110.0, 30.0]]),
                ("j", &[[160.0, 10.0, 110.0, 30.0]]),
                ("h", &[[10.0, 50.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;border:10px solid black'><div id=i style='height:60px;width:30px;background:teal'></div><div id=j style='height:30px;width:30px;background:blue'></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 70.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 40.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                ("i", &[[20.0, 20.0, 30.0, 30.0], [160.0, 10.0, 30.0, 30.0]]),
                ("j", &[[50.0, 20.0, 30.0, 30.0]]),
                ("h", &[[10.0, 50.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=a style='height:40px'></div><div id=f style='display:flex;break-inside:avoid;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1'></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("a", &[[10.0, 10.0, 140.0, 40.0]]),
                ("f", &[[150.0, 10.0, 130.0, 70.0]]),
                ("i", &[[160.0, 20.0, 110.0, 50.0]]),
                ("h", &[[10.0, 80.0, 280.0, 10.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple;column-fill:auto;height:100px'><div id=f style='display:flex;width:130px;height:150px;border:10px solid black'><div id=i style='flex:1'></div></div><div id=h style='column-span:all;height:10px'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 75.0], [150.0, 10.0, 130.0, 75.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 65.0], [160.0, 10.0, 110.0, 65.0]],
                ),
                ("h", &[[10.0, 85.0, 280.0, 10.0]]),
            ],
        ),
    ];
    check(cases);
}
