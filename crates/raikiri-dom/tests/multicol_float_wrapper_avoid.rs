//! A block that avoids a column break before or after it inside a wrapper
//! that holds a float, or a wrapper that holds a float and avoids a break
//! around itself, in balanced columns: the column end moves up to the last
//! break in the column that is not avoided, and the columns grow where
//! there is none, as in Chromium (CSS Fragmentation 3, 3.2 and 4.4).
//!
//! The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment, with a zero body margin.
//!
//! https://drafts.csswg.org/css-break-3/#break-between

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

/// Avoided breaks between the blocks of a wrapper that holds a float, and
/// around such a wrapper.
#[test]
fn a_column_end_moves_up_past_an_avoided_break_beside_floats() {
    let cases: &[Case] = &[
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div><div id=fl style='float:left;width:20px;height:10px'></div><div id=a>aa</div><div id=b style='break-after:avoid'>bb</div><div id=d>dd</div><div id=e>ee</div></div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 20.0]]),
                ("fl", &[[0.0, 0.0, 20.0, 10.0]]),
                ("a", &[[0.0, 0.0, 100.0, 10.0]]),
                ("b", &[[100.0, 0.0, 100.0, 10.0]]),
                ("d", &[[100.0, 10.0, 100.0, 10.0]]),
                ("e", &[[200.0, 0.0, 100.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div style='break-after:avoid'><div id=fl style='float:left;width:20px;height:10px'></div><div id=a>aa</div><div id=b>bb</div></div><div id=d>dd</div><div id=e>ee</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 20.0]]),
                ("fl", &[[0.0, 0.0, 20.0, 10.0]]),
                ("a", &[[0.0, 0.0, 100.0, 10.0]]),
                ("b", &[[100.0, 0.0, 100.0, 10.0]]),
                ("d", &[[100.0, 10.0, 100.0, 10.0]]),
                ("e", &[[200.0, 0.0, 100.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div id=a>aa</div><div style='break-before:avoid'><div id=fl style='float:left;width:20px;height:10px'></div><div id=b>bb</div><div id=d>dd</div></div><div id=e>ee</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 20.0]]),
                ("a", &[[0.0, 0.0, 100.0, 10.0]]),
                ("fl", &[[0.0, 10.0, 20.0, 10.0]]),
                ("b", &[[0.0, 10.0, 100.0, 10.0]]),
                ("d", &[[100.0, 0.0, 100.0, 10.0]]),
                ("e", &[[100.0, 10.0, 100.0, 10.0]]),
            ],
        ),
    ];
    check(cases);
}

/// More wrappers with floats, avoided breaks and blocks of several lines.
#[test]
fn wrappers_with_floats_and_avoided_breaks_follow_chromium() {
    let cases: &[Case] = &[
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div style=''><div id=f0 style='float:right;width:40px;height:10px'></div><div id=b0 style='break-before:avoid'>aaaa aaaa aaaa</div><div id=b1 style=''>aa aa</div><div id=b2 style='break-after:avoid'>aaaa aaaa aaaa</div><div id=b3 style='break-before:avoid'>aa aa</div></div><div id=b4 style=''>aaaa aaaa aaaa</div><div id=b5 style=''>aa aa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 40.0]]),
                ("f0", &[[110.0, 0.0, 40.0, 10.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 20.0]]),
                ("b1", &[[0.0, 20.0, 150.0, 10.0]]),
                ("b2", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b3", &[[150.0, 10.0, 150.0, 10.0]]),
                ("b4", &[[150.0, 20.0, 150.0, 10.0]]),
                ("b5", &[[150.0, 30.0, 150.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div style='break-after:avoid'><div id=f0 style='float:left;width:40px;height:40px'></div><div id=b0 style='break-before:avoid-column'>aa aa aa aa aa</div><div id=b1 style=''>aa aa</div></div><div id=b2 style=''>aa aa</div><div id=b3 style='break-before:avoid'>aa aa aa aa aa</div><div style='break-after:avoid'><div id=b4 style='break-after:avoid'>aaaa aaaa aaaa</div><div id=b5 style=''>aa aa</div></div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 50.0]]),
                ("f0", &[[0.0, 0.0, 40.0, 40.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 20.0]]),
                ("b1", &[[0.0, 20.0, 150.0, 10.0]]),
                ("b2", &[[0.0, 30.0, 150.0, 10.0]]),
                ("b3", &[[0.0, 40.0, 150.0, 10.0]]),
                ("b4", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b5", &[[150.0, 10.0, 150.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div style=''><div id=f0 style='float:left;width:40px;height:40px'></div><div id=b0 style='break-before:avoid'>aa</div><div id=b1 style=''>aa</div><div id=b2 style=''>aa aa</div></div><div style='break-before:avoid'><div id=f3 style='float:right;width:20px;height:10px'></div><div id=b3 style=''>aa aa aa aa aa</div><div id=b4 style='break-after:avoid'>aa</div><div id=b5 style=''>aaaa aaaa aaaa</div></div><div id=b6 style='break-after:avoid'>aa aa aa aa aa</div><div id=b7 style='break-before:avoid'>aa aa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 50.0]]),
                ("f0", &[[0.0, 0.0, 40.0, 40.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 10.0]]),
                ("b1", &[[0.0, 10.0, 150.0, 10.0]]),
                ("b2", &[[0.0, 20.0, 150.0, 10.0]]),
                ("f3", &[[130.0, 30.0, 20.0, 10.0]]),
                ("b3", &[[0.0, 30.0, 150.0, 20.0]]),
                ("b4", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b5", &[[150.0, 10.0, 150.0, 10.0]]),
                ("b6", &[[150.0, 20.0, 150.0, 10.0]]),
                ("b7", &[[150.0, 30.0, 150.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div style='break-after:avoid'><div id=f0 style='float:left;width:40px;height:20px'></div><div id=b0 style='break-before:avoid'>aa aa aa aa aa</div><div id=b1 style=''>aa aa</div><div id=b2 style=''>aa aa</div><div id=b3 style='break-before:avoid'>aaaa aaaa aaaa</div></div><div id=b4 style=''>aa aa aa aa aa</div><div id=b5 style=''>aa</div><div style='break-before:avoid'><div id=f6 style='float:right;width:20px;height:40px'></div><div id=b6 style=''>aaaa aaaa aaaa</div><div id=b7 style='break-before:avoid'>aaaa aaaa aaaa</div></div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 60.0]]),
                ("f0", &[[0.0, 0.0, 40.0, 20.0]]),
                ("b0", &[[0.0, 0.0, 100.0, 30.0]]),
                ("b1", &[[0.0, 30.0, 100.0, 10.0]]),
                ("b2", &[[100.0, 0.0, 100.0, 10.0]]),
                ("b3", &[[100.0, 10.0, 100.0, 20.0]]),
                ("b4", &[[100.0, 30.0, 100.0, 20.0]]),
                ("b5", &[[200.0, 0.0, 100.0, 10.0]]),
                ("f6", &[[280.0, 10.0, 20.0, 40.0]]),
                ("b6", &[[200.0, 10.0, 100.0, 30.0]]),
                ("b7", &[[200.0, 40.0, 100.0, 20.0]]),
            ],
        ),
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div style=''><div id=f0 style='float:left;width:20px;height:40px'></div><div id=b0 style='break-after:avoid'>aa aa</div><div id=b1 style=''>aa aa aa aa aa</div></div><div id=b2 style=''>aaaa aaaa aaaa</div><div id=b3 style=''>aaaa aaaa aaaa</div><div style='break-before:avoid'><div id=f4 style='float:right;width:20px;height:20px'></div><div id=b4 style=''>aa aa aa aa aa</div><div id=b5 style=''>aaaa aaaa aaaa</div><div id=b6 style='break-after:avoid'>aa aa aa aa aa</div><div id=b7 style=''>aaaa aaaa aaaa</div></div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 60.0]]),
                ("f0", &[[0.0, 0.0, 20.0, 40.0]]),
                ("b0", &[[0.0, 0.0, 100.0, 10.0]]),
                ("b1", &[[0.0, 10.0, 100.0, 20.0]]),
                ("b2", &[[0.0, 30.0, 100.0, 20.0]]),
                ("b3", &[[100.0, 0.0, 100.0, 20.0]]),
                ("f4", &[[180.0, 20.0, 20.0, 20.0]]),
                ("b4", &[[100.0, 20.0, 100.0, 20.0]]),
                ("b5", &[[100.0, 40.0, 100.0, 20.0]]),
                ("b6", &[[200.0, 0.0, 100.0, 20.0]]),
                ("b7", &[[200.0, 20.0, 100.0, 20.0]]),
            ],
        ),
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div style=''><div id=f0 style='float:right;width:40px;height:10px'></div><div id=b0 style=''>aaaa aaaa aaaa</div><div id=b1 style=''>aa aa aa aa aa</div><div id=b2 style='break-after:avoid'>aa</div></div><div style='break-before:avoid'><div id=f3 style='float:right;width:20px;height:20px'></div><div id=b3 style=''>aaaa aaaa aaaa</div><div id=b4 style=''>aa aa</div><div id=b5 style='break-before:avoid'>aa</div><div id=b6 style=''>aaaa aaaa aaaa</div></div><div id=b7 style='break-before:avoid-column'>aa aa</div><div id=b8 style='break-before:avoid'>aa aa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 60.0]]),
                ("f0", &[[110.0, 0.0, 40.0, 10.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 20.0]]),
                ("b1", &[[0.0, 20.0, 150.0, 10.0]]),
                ("b2", &[[0.0, 30.0, 150.0, 10.0]]),
                ("f3", &[[130.0, 40.0, 20.0, 20.0]]),
                ("b3", &[[0.0, 40.0, 150.0, 20.0]]),
                ("b4", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b5", &[[150.0, 10.0, 150.0, 10.0]]),
                ("b6", &[[150.0, 20.0, 150.0, 10.0]]),
                ("b7", &[[150.0, 30.0, 150.0, 10.0]]),
                ("b8", &[[150.0, 40.0, 150.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div id=b0 style='break-before:avoid-column'>aaaa aaaa aaaa</div><div id=b1 style='break-after:avoid'>aa</div><div style='break-before:avoid'><div id=f2 style='float:right;width:40px;height:20px'></div><div id=b2 style='break-before:avoid'>aa aa aa aa aa</div><div id=b3 style='break-after:avoid'>aa</div><div id=b4 style=''>aaaa aaaa aaaa</div><div id=b5 style=''>aaaa aaaa aaaa</div></div><div id=b6 style=''>aa</div><div id=b7 style='break-after:avoid'>aa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 50.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 10.0]]),
                ("b1", &[[0.0, 10.0, 150.0, 10.0]]),
                ("f2", &[[110.0, 20.0, 40.0, 20.0]]),
                ("b2", &[[0.0, 20.0, 150.0, 20.0]]),
                ("b3", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b4", &[[150.0, 10.0, 150.0, 10.0]]),
                ("b5", &[[150.0, 20.0, 150.0, 10.0]]),
                ("b6", &[[150.0, 30.0, 150.0, 10.0]]),
                ("b7", &[[150.0, 40.0, 150.0, 10.0]]),
            ],
        ),
        (
            "<div id=o style='columns:2;column-gap:0;width:300px'><div style='break-after:avoid'><div id=f0 style='float:left;width:20px;height:20px'></div><div id=b0 style='break-before:avoid'>aa aa</div><div id=b1 style=''>aaaa aaaa aaaa</div><div id=b2 style=''>aa aa</div><div id=b3 style=''>aa aa</div></div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 30.0]]),
                ("f0", &[[0.0, 0.0, 20.0, 20.0]]),
                ("b0", &[[0.0, 0.0, 150.0, 10.0]]),
                ("b1", &[[0.0, 10.0, 150.0, 20.0]]),
                ("b2", &[[150.0, 0.0, 150.0, 10.0]]),
                ("b3", &[[150.0, 10.0, 150.0, 10.0]]),
            ],
        ),
    ];
    check(cases);
}

/// A block that a moved-up column end sends to the next column starts at its
/// top, not where it would have gone beside the float left behind.
#[test]
fn a_block_moved_to_the_next_column_leaves_the_floats_behind() {
    let cases: &[Case] = &[
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div style=''><div id=f0 style='float:left;width:40px;height:40px'></div><div id=b0 style=''>aaaa aaaa aaaa</div><div id=b1 style=''>aa aa</div><div id=b2 style='break-before:avoid'>aa aa</div></div><div id=b3 style='break-before:avoid'>aaaa aaaa aaaa</div><div id=b4 style=''>aa aa</div><div id=b5 style='break-before:avoid'>aaaa aaaa aaaa</div><div id=b6 style='break-before:avoid'>aaaa aaaa aaaa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 50.0]]),
                ("f0", &[[0.0, 0.0, 40.0, 40.0]]),
                ("b0", &[[0.0, 0.0, 100.0, 30.0]]),
                ("b1", &[[100.0, 0.0, 100.0, 10.0]]),
                ("b2", &[[100.0, 10.0, 100.0, 10.0]]),
                ("b3", &[[100.0, 20.0, 100.0, 20.0]]),
                ("b4", &[[200.0, 0.0, 100.0, 10.0]]),
                ("b5", &[[200.0, 10.0, 100.0, 20.0]]),
                ("b6", &[[200.0, 30.0, 100.0, 20.0]]),
            ],
        ),
        (
            "<div id=o style='columns:3;column-gap:0;width:300px'><div style='break-before:avoid'><div id=f0 style='float:right;width:20px;height:20px'></div><div id=b0 style=''>aa aa</div><div id=b1 style='break-after:avoid'>aa</div><div id=b2 style='break-after:avoid'>aa aa</div><div id=b3 style='break-after:avoid'>aa</div></div><div id=b4 style='break-before:avoid'>aaaa aaaa aaaa</div><div id=b5 style='break-after:avoid'>aa</div></div>",
            &[
                ("o", &[[0.0, 0.0, 300.0, 50.0]]),
                ("f0", &[[80.0, 0.0, 20.0, 20.0]]),
                ("b0", &[[0.0, 0.0, 100.0, 10.0]]),
                ("b1", &[[100.0, 0.0, 100.0, 10.0]]),
                ("b2", &[[100.0, 10.0, 100.0, 10.0]]),
                ("b3", &[[100.0, 20.0, 100.0, 10.0]]),
                ("b4", &[[100.0, 30.0, 100.0, 20.0]]),
                ("b5", &[[200.0, 0.0, 100.0, 10.0]]),
            ],
        ),
    ];
    check(cases);
}
