//! A table in the collapsing border model has no padding (CSS 2.1 §17.6.2,
//! "In this model, a table does not have padding"; CSS Tables 3 says the
//! same). Whatever padding such a table states, its cells start at its border
//! edge and the table is no larger than its cells and its own border, in
//! every writing mode, wherever the table sits, and for a `::before` or
//! `::after` box that is such a table. The separated model keeps
//! the padding.
//!
//! The expected boxes are the ones Chromium computes for the same markup in an
//! 800px by 600px viewport, with the body margin of 8px and a font of 10px
//! Ahem: each is an element's left, top, width and height. Cells with a
//! border of their own are not compared: Chromium gives each cell half of the
//! collapsed border on every side, where a cell here contains the whole of it.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// The left, top, width and height of the element `id` in `body`, on the first
/// page of 800px by 600px.
fn border_box(body: &str, id: &str) -> [f32; 4] {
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
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    let fragment = page
        .fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some(id));
    let rect = fragment.expect("a fragment for the element").rect();
    [rect.x, rect.y, rect.width, rect.height]
}

/// Layout units are 1/64px; allow a little more for the 32-bit sums.
const TOLERANCE: f32 = 0.04;

/// A label, the markup, and the boxes Chromium gives for some of its elements.
struct Case {
    label: &'static str,
    body: &'static str,
    expected: &'static [(&'static str, [f32; 4])],
}

#[test]
fn a_collapsing_table_ignores_its_padding() {
    let cases = [
        Case {
            label: "basic",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "border",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px;border:4px solid\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 20.0, 20.0]),
                ("after", [8.0, 28.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "separate",
            body: "<table id=t style=\"border-spacing:0;padding:10px\"><tr><td id=c style=\"padding:0\">X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 30.0, 30.0]),
                ("c", [18.0, 18.0, 10.0, 10.0]),
                ("after", [8.0, 38.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "percent",
            body: "<div style=\"width:200px\"><table id=t style=\"border-collapse:collapse;padding:10%\"><tr><td id=c>X</td></tr></table></div><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "width",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px;width:100px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 100.0, 12.0]),
                ("c", [8.0, 8.0, 100.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "widthbb",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px;width:100px;height:50px;box-sizing:border-box\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 100.0, 50.0]),
                ("c", [8.0, 8.0, 100.0, 50.0]),
                ("after", [8.0, 58.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "height",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px;height:50px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 50.0]),
                ("c", [8.0, 8.0, 12.0, 50.0]),
                ("after", [8.0, 58.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "inline",
            body: "<div><table id=t style=\"display:inline-table;border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table><span id=after>X</span></div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [20.0, 11.0, 10.0, 10.0]),
            ],
        },
        Case {
            label: "vertical",
            body: "<table id=t style=\"writing-mode:vertical-rl;border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "abspos",
            body: "<div style=\"position:relative\"><table id=t style=\"position:absolute;top:0;left:0;border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table></div>",
            expected: &[("t", [8.0, 8.0, 12.0, 12.0]), ("c", [8.0, 8.0, 12.0, 12.0])],
        },
        Case {
            label: "flex",
            body: "<div style=\"display:flex\"><table id=t style=\"border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table><div id=after>X</div></div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [20.0, 8.0, 10.0, 12.0]),
            ],
        },
        Case {
            label: "float",
            body: "<table id=t style=\"float:left;border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 8.0, 12.0, 12.0]),
                ("after", [8.0, 8.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "shrink",
            body: "<div style=\"display:inline-block\" id=w><table id=t style=\"border-collapse:collapse;padding:10px\"><tr><td id=c>XX X</td></tr></table></div>",
            expected: &[
                ("w", [8.0, 8.0, 42.0, 12.0]),
                ("t", [8.0, 8.0, 42.0, 12.0]),
                ("c", [8.0, 8.0, 42.0, 12.0]),
            ],
        },
        Case {
            label: "twocell",
            body: "<table id=t style=\"border-collapse:collapse;padding:5px 7px 3px 9px;border:2px solid\"><tr><td id=c style=\"border:1px solid\">X</td><td id=d style=\"border:6px solid\">X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 38.0, 24.0]),
                ("after", [8.0, 32.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "grid",
            body: "<div style=\"display:grid\"><table id=t style=\"border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table></div><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 784.0, 12.0]),
                ("c", [8.0, 8.0, 784.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "rtl",
            body: "<table id=t dir=rtl style=\"border-collapse:collapse;padding:3px 10px 5px 20px\"><tr><td id=c>X</td><td id=d>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 24.0, 12.0]),
                ("c", [20.0, 8.0, 12.0, 12.0]),
                ("d", [8.0, 8.0, 12.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "fixed",
            body: "<table id=t style=\"table-layout:fixed;width:200px;border-collapse:collapse;padding:10px\"><tr><td id=c>X</td><td id=d>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 200.0, 12.0]),
                ("c", [8.0, 8.0, 100.0, 12.0]),
                ("d", [108.0, 8.0, 100.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "nested",
            body: "<table style=\"border-collapse:collapse\"><tr><td id=o><table id=t style=\"border-collapse:collapse;padding:10px\"><tr><td id=c>X</td></tr></table></td></tr></table><div id=after>X</div>",
            expected: &[
                ("o", [8.0, 8.0, 14.0, 14.0]),
                ("t", [9.0, 9.0, 12.0, 12.0]),
                ("c", [9.0, 9.0, 12.0, 12.0]),
                ("after", [8.0, 22.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "divtable",
            body: "<div id=t style=\"display:table;border-collapse:collapse;padding:10px\"><div id=c style=\"display:table-cell\">X</div></div><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 10.0, 10.0]),
                ("c", [8.0, 8.0, 10.0, 10.0]),
                ("after", [8.0, 18.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "verticalpct",
            body: "<div style=\"height:200px;writing-mode:vertical-rl\"><table id=t style=\"border-collapse:collapse;padding:10%\"><tr><td id=c>X</td></tr></table></div>",
            expected: &[("t", [8.0, 8.0, 12.0, 12.0]), ("c", [8.0, 8.0, 12.0, 12.0])],
        },
        Case {
            label: "minmax",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px;min-width:50px;max-height:5px\"><tr><td id=c>X</td></tr></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 50.0, 12.0]),
                ("c", [8.0, 8.0, 50.0, 12.0]),
                ("after", [8.0, 20.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "thead",
            body: "<table id=t style=\"border-collapse:collapse;padding:10px\"><thead><tr><td id=h>X</td></tr></thead><tbody><tr><td id=c>X</td></tr></tbody></table><div id=after>X</div>",
            expected: &[
                ("t", [8.0, 8.0, 12.0, 24.0]),
                ("h", [8.0, 8.0, 12.0, 12.0]),
                ("c", [8.0, 20.0, 12.0, 12.0]),
                ("after", [8.0, 32.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "pseudotable",
            body: "<style>#p::before{content:'X';display:table;border-collapse:collapse;padding:10px}</style><div id=p>Y</div><div id=after>X</div>",
            expected: &[
                ("p", [8.0, 8.0, 784.0, 20.0]),
                ("after", [8.0, 28.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "pseudoinlinetable",
            body: "<style>#p::before{content:'X';display:inline-table;border-collapse:collapse;padding:10px}</style><div id=p>Y<span id=s>Z</span></div><div id=after>X</div>",
            expected: &[
                ("p", [8.0, 8.0, 784.0, 10.0]),
                ("s", [28.0, 8.0, 10.0, 10.0]),
                ("after", [8.0, 18.0, 784.0, 10.0]),
            ],
        },
        Case {
            label: "pseudoseparate",
            body: "<style>#p::before{content:'X';display:table;padding:10px}</style><div id=p>Y</div><div id=after>X</div>",
            expected: &[
                ("p", [8.0, 8.0, 784.0, 40.0]),
                ("after", [8.0, 48.0, 784.0, 10.0]),
            ],
        },
    ];
    for case in cases {
        for (id, want) in case.expected {
            let found = border_box(case.body, id);
            let matches = found
                .iter()
                .zip(want)
                .all(|(got, want)| (got - want).abs() <= TOLERANCE);
            assert!(
                matches,
                "{}: #{id} is {found:?}, expected {want:?} (left, top, width, height)",
                case.label
            );
        }
    }
}
