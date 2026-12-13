//! A column container nested in the columns of another one, whose paragraph
//! is broken at its own column width and split in its own columns.
//!
//! Text next to a `column-span: all` block forms groups of lines above and
//! below the spanner, each balanced over the columns on its own (CSS
//! Multi-column 1, 6.1), in a nested container as in an outermost one. The
//! lines of a nested container go to its own columns, also where a block,
//! flex or grid box holds it in the outer columns; the outer columns only move
//! the box as a whole. The outer container fills its columns in turn and is
//! tall enough for the nested one, which therefore stays in its first column.
//!
//! The text is Ahem at 10px with a line height of 10px, and the default
//! `orphans: 2` and `widows: 2` keep two lines of a group together. The
//! expected border boxes are the ones Chromium lays out for the same markup,
//! in an 800px by 600px viewport with no body margin.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// The outer container: two columns of 200px, filled in turn.
const OUTER: &str = "<div style='columns:2;gap:0;width:400px;height:200px;column-fill:auto'>";

/// A nested container of two 100px columns: three lines, a spanner, and four
/// lines.
const NESTED_WITH_SPANNER: &str = "<div id=m style='columns:2;gap:0;width:200px'>\
     <span id=a>A</span><br><span id=b>B</span><br><span id=b2>B</span>\
     <div id=s style='column-span:all'>S</div>\
     <span id=c>C</span><br><span id=d>D</span><br><span id=e>E</span><br><span id=f>F</span></div>";

/// A nested container of two 100px columns that holds four lines.
const NESTED_LINES: &str = "<div id=m style='columns:2;gap:0;width:200px'>\
     <span id=a>A</span><br><span id=b>B</span><br><span id=b2>B</span><br><span id=c>C</span></div>";

/// Every border box `(x, y, width, height)` of each element with an `id`,
/// in the order of the fragments, when `body` is laid out on an 800px by
/// 600px page.
fn boxes(body: &str) -> Vec<(String, [f32; 4])> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 10px/10px Ahem }}</style>{body}"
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
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), [rect.x, rect.y, rect.width, rect.height]))
        })
        .collect()
}

/// The boxes of `id`, in the order of its fragments.
fn boxes_of(boxes: &[(String, [f32; 4])], id: &str) -> Vec<[f32; 4]> {
    boxes
        .iter()
        .filter(|(name, _)| name == id)
        .map(|(_, rect)| *rect)
        .collect()
}

/// The boxes of the nested container with a spanner whose top is `top`: two
/// lines and one above the spanner, and two lines in each column below it.
fn assert_groups_at(body: &str, top: f32) {
    let boxes = boxes(body);
    let expected: [(&str, [f32; 4]); 9] = [
        ("m", [0.0, top, 200.0, 50.0]),
        ("a", [0.0, top, 10.0, 10.0]),
        ("b", [0.0, top + 10.0, 10.0, 10.0]),
        ("b2", [100.0, top, 10.0, 10.0]),
        ("s", [0.0, top + 20.0, 200.0, 10.0]),
        ("c", [0.0, top + 30.0, 10.0, 10.0]),
        ("d", [0.0, top + 40.0, 10.0, 10.0]),
        ("e", [100.0, top + 30.0, 10.0, 10.0]),
        ("f", [100.0, top + 40.0, 10.0, 10.0]),
    ];
    for (id, rect) in expected {
        assert_eq!(boxes_of(&boxes, id), vec![rect], "{id} in {body}");
    }
}

#[test]
fn a_nested_container_balances_the_lines_around_its_spanner() {
    assert_groups_at(&format!("{OUTER}{NESTED_WITH_SPANNER}</div>"), 0.0);
}

#[test]
fn a_nested_container_inside_a_block_keeps_its_groups_in_its_own_columns() {
    assert_groups_at(
        &format!("{OUTER}<div style='padding-top:1px'>{NESTED_WITH_SPANNER}</div></div>"),
        1.0,
    );
}

#[test]
fn a_nested_container_in_a_flex_or_grid_box_keeps_its_groups_in_its_own_columns() {
    for wrapper in [
        "display:flex",
        "display:flex;flex-direction:column",
        "display:grid",
    ] {
        assert_groups_at(
            &format!("{OUTER}<div style='{wrapper}'>{NESTED_WITH_SPANNER}</div></div>"),
            0.0,
        );
    }
}

#[test]
fn a_nested_container_inside_a_block_keeps_its_lines_in_its_own_columns() {
    let boxes = boxes(&format!(
        "{OUTER}<div style='padding-top:1px'>{NESTED_LINES}</div></div>"
    ));
    let expected: [(&str, [f32; 4]); 5] = [
        ("m", [0.0, 1.0, 200.0, 20.0]),
        ("a", [0.0, 1.0, 10.0, 10.0]),
        ("b", [0.0, 11.0, 10.0, 10.0]),
        ("b2", [100.0, 1.0, 10.0, 10.0]),
        ("c", [100.0, 11.0, 10.0, 10.0]),
    ];
    for (id, rect) in expected {
        assert_eq!(boxes_of(&boxes, id), vec![rect], "{id}");
    }
}
