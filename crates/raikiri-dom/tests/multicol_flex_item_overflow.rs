//! Content of flex and grid items that overflows its container in a
//! multi-column container: what reaches past the block end of the container
//! continues in the columns after the container's last piece, while the boxes
//! after the container follow its own block end (CSS Fragmentation 3, 4.4;
//! CSS Flexbox 1, 12).
//!
//! The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment, with a zero body margin, clipped to
//! the container: here, what the painter shows of each piece of the border
//! box of an element with an `id`, cut by the clips around it.
//!
//! https://drafts.csswg.org/css-break-3/#breaking-rules
//! https://drafts.csswg.org/css-flexbox-1/#pagination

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

/// The content of a flex or grid item that reaches past the block end of its
/// container continues in the next column, whether the container lays its
/// items out in a row or a column, sizes its border box or its content box,
/// or holds other items that stay inside it.
#[test]
fn a_flex_items_content_that_overflows_the_container_continues_in_the_next_column() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;flex-direction:column;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;min-height:0;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black;box-sizing:content-box;'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                (
                    "f",
                    &[[10.0, 10.0, 150.0, 80.0], [150.0, 10.0, 150.0, 10.0]],
                ),
                ("i", &[[20.0, 20.0, 130.0, 70.0]]),
                (
                    "g",
                    &[[30.0, 30.0, 110.0, 60.0], [170.0, 10.0, 110.0, 80.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:grid;width:130px;height:70px;border:10px solid black;'><div id=i style='border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                (
                    "i",
                    &[
                        [20.0, 20.0, 110.0, 70.0],
                        [160.0, 10.0, 110.0, 80.0],
                        [300.0, 10.0, 110.0, 10.0],
                    ],
                ),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div><div id=j style='flex:1;border:10px solid teal'><div id=k style='height:60px;background:red'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 55.0, 50.0]]),
                ("g", &[[30.0, 30.0, 35.0, 60.0], [170.0, 10.0, 35.0, 80.0]]),
                ("j", &[[75.0, 20.0, 55.0, 50.0]]),
                ("k", &[[85.0, 30.0, 35.0, 60.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:40px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 40.0]]),
            ],
        ),
    ];
    check(cases);
}

/// The boxes after the container follow its own block end, not what
/// overflows it, so the overflow paints over them in the next column.
#[test]
fn the_boxes_after_the_container_follow_its_own_block_end() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:20px;background:blue'></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
                (
                    "a",
                    &[[10.0, 80.0, 140.0, 10.0], [150.0, 10.0, 140.0, 10.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;flex-direction:column;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;min-height:0;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:20px;background:blue'></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
                (
                    "a",
                    &[[10.0, 80.0, 140.0, 10.0], [150.0, 10.0, 140.0, 10.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=b style='height:20px;background:blue'></div><div id=f style='display:flex;width:130px;height:50px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:120px'></div></div></div></div>",
            &[
                ("b", &[[10.0, 10.0, 140.0, 20.0]]),
                ("f", &[[10.0, 30.0, 130.0, 50.0]]),
                ("i", &[[20.0, 40.0, 110.0, 30.0]]),
                ("g", &[[30.0, 50.0, 90.0, 40.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:30px;border:10px solid black;'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:60px'></div></div></div><div id=f2 style='display:flex;width:130px;height:30px;border:10px solid black;'><div id=i2 style='flex:1;border:10px solid teal'><div id=g2 style='border:10px solid orange;height:60px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 30.0]]),
                ("i", &[[20.0, 20.0, 110.0, 20.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0]]),
                ("f2", &[[10.0, 40.0, 130.0, 30.0]]),
                ("i2", &[[20.0, 50.0, 110.0, 20.0]]),
                ("g2", &[[30.0, 60.0, 90.0, 30.0], [170.0, 10.0, 90.0, 30.0]]),
            ],
        ),
    ];
    check(cases);
}

/// The overflow continues through as many columns as it needs, into overflow
/// columns past the last one, after a container that itself breaks across
/// columns, and with the blocks inside the item and the absolutely
/// positioned boxes the container holds where layout puts them.
#[test]
fn the_overflow_continues_through_as_many_columns_as_it_needs() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:3;column-gap:0;column-fill:auto;width:450px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:300px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                (
                    "g",
                    &[
                        [30.0, 30.0, 90.0, 60.0],
                        [173.33, 10.0, 90.0, 80.0],
                        [316.67, 10.0, 90.0, 80.0],
                        [460.0, 10.0, 90.0, 80.0],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black;'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:400px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                (
                    "g",
                    &[
                        [30.0, 30.0, 90.0, 60.0],
                        [170.0, 10.0, 90.0, 80.0],
                        [310.0, 10.0, 90.0, 80.0],
                        [450.0, 10.0, 90.0, 80.0],
                        [590.0, 10.0, 90.0, 80.0],
                        [730.0, 10.0, 90.0, 20.0],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:120px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:200px'></div></div></div></div>",
            &[
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 80.0], [150.0, 10.0, 130.0, 40.0]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 70.0], [160.0, 10.0, 110.0, 30.0]],
                ),
                (
                    "g",
                    &[
                        [30.0, 30.0, 90.0, 60.0],
                        [170.0, 10.0, 90.0, 80.0],
                        [310.0, 10.0, 90.0, 60.0],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=w><div id=g style='border:10px solid orange;height:70px'></div><div id=h style='border:10px solid green;height:70px'></div></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("w", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 10.0]]),
                ("h", &[[170.0, 20.0, 90.0, 70.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;position:relative;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div><div id=p style='position:absolute;top:0;left:0;width:20px;height:20px;background:red'></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
                ("p", &[[20.0, 20.0, 20.0, 20.0]]),
            ],
        ),
    ];
    check(cases);
}

/// Columns that balance, and columns that fill in turn up to a maximum
/// height, are tall enough to hold what overflows the container as content
/// of its own, which the block-end margin of the container does not
/// follow, while a single column that nothing bounds holds it all.
#[test]
fn columns_of_a_height_to_find_are_tall_enough_for_the_overflow() {
    let cases: &[Case] = &[
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black;'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:60px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
                (
                    "a",
                    &[[10.0, 80.0, 140.0, 10.0], [150.0, 10.0, 140.0, 50.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:200px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 155.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 115.0], [170.0, 10.0, 90.0, 25.0]]),
                (
                    "a",
                    &[[10.0, 80.0, 140.0, 65.0], [150.0, 10.0, 140.0, 135.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=b style='height:60px;background:blue'></div><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 130.0]]),
                ("b", &[[10.0, 10.0, 140.0, 60.0]]),
                (
                    "f",
                    &[[10.0, 70.0, 130.0, 50.0], [150.0, 10.0, 130.0, 20.0]],
                ),
                (
                    "i",
                    &[[20.0, 80.0, 110.0, 40.0], [160.0, 10.0, 110.0, 10.0]],
                ),
                ("g", &[[30.0, 90.0, 90.0, 30.0], [170.0, 10.0, 90.0, 110.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:3;column-gap:0;width:450px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 450.0, 73.34]]),
                (
                    "f",
                    &[[10.0, 10.0, 130.0, 53.34], [153.33, 10.0, 130.0, 16.66]],
                ),
                (
                    "i",
                    &[[20.0, 20.0, 110.0, 43.34], [163.33, 10.0, 110.0, 6.66]],
                ),
                (
                    "g",
                    &[
                        [30.0, 30.0, 90.0, 33.34],
                        [173.33, 10.0, 90.0, 53.34],
                        [316.67, 10.0, 90.0, 53.31],
                    ],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:30px;border:10px solid black;'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:60px'></div></div></div><div id=a style='height:100px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 85.0]]),
                ("f", &[[10.0, 10.0, 130.0, 30.0]]),
                ("i", &[[20.0, 20.0, 110.0, 20.0]]),
                ("g", &[[30.0, 30.0, 90.0, 45.0], [170.0, 10.0, 90.0, 15.0]]),
                (
                    "a",
                    &[[10.0, 40.0, 140.0, 35.0], [150.0, 10.0, 140.0, 65.0]],
                ),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;max-height:100px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;column-fill:auto;max-height:200px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:60px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 180.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 140.0]]),
                ("a", &[[10.0, 80.0, 140.0, 60.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;column-fill:auto;max-height:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 180.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 140.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 140.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;max-height:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;margin-bottom:20px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 180.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 140.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;width:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;margin-bottom:20px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 100.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 60.0], [170.0, 10.0, 90.0, 80.0]]),
            ],
        ),
        (
            "<div id=mc style='column-count:2;column-gap:0;column-fill:auto;width:300px;max-height:300px;border:10px solid purple'><div id=f style='display:flex;width:130px;height:70px;margin-bottom:20px;border:10px solid black'><div id=i style='flex:1;border:10px solid teal'><div id=g style='border:10px solid orange;height:140px'></div></div></div><div id=a style='height:30px;background:blue'></div></div>",
            &[
                ("mc", &[[0.0, 0.0, 300.0, 180.0]]),
                ("f", &[[10.0, 10.0, 130.0, 70.0]]),
                ("i", &[[20.0, 20.0, 110.0, 50.0]]),
                ("g", &[[30.0, 30.0, 90.0, 140.0]]),
                ("a", &[[10.0, 100.0, 140.0, 30.0]]),
            ],
        ),
    ];
    check(cases);
}
