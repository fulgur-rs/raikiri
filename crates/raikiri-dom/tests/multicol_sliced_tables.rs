//! Tables, flex and grid containers that the columns of a multicol container
//! slice whole: inside a block wrapper, with boxes in their cells that
//! overflow those boxes, and with a size-contained caption that moves to the
//! next column. The expected rectangles are what Chromium reports through
//! `getClientRects()` for each fragment that shows something, on a page with
//! no body margin.

use raikiri_html::{
    LayoutOptions, LayoutStatus, RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The `(x, y, width, height)` that each fragment of each element with an
/// `id` in `body` shows in columns `column_height` tall, the fragments that
/// show nothing left out. A piece cut from a whole box reaches from its top
/// to the end of the box, and its column clips it.
fn shown(body: &str, column_height: f32) -> Vec<(String, [f32; 4])> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0 }}</style>{body}"
    );
    let resources = RenderResources::new();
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
    let page = result.page(0).expect("one page");
    let dom = page.dom();
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            let top = rect.y.max(0.0);
            let bottom = (rect.y + rect.height).min(column_height);
            (bottom > top).then(|| (id.to_string(), [rect.x, top, rect.width, bottom - top]))
        })
        .collect()
}

/// Checks the fragments that `body` shows of each id against `expected`.
fn check(body: &str, column_height: f32, expected: &[(&str, &[[f32; 4]])]) {
    let got = shown(body, column_height);
    for &(id, rects) in expected {
        let fragments: Vec<[f32; 4]> = got
            .iter()
            .filter(|(name, _)| name == id)
            .map(|(_, rect)| *rect)
            .collect();
        assert_eq!(fragments, rects, "#{id} in {body}");
    }
}

/// A table or a column flex container in a wrapper with a background is cut
/// at the column end with the wrapper, where neither was cut at all before.
#[test]
fn a_container_in_a_wrapper_is_cut_with_the_wrapper() {
    let columns = |inner: &str| {
        format!(
            "<div style='columns:2; gap:0; column-fill:auto; height:100px; width:100px'>\
             <div id=w style='background:yellow'>{inner}</div></div>"
        )
    };
    check(
        &columns(
            "<div style='display:table'>\
             <div id=r1 style='display:table-row; height:60px'>\
             <div style='display:table-cell; width:20px'></div></div>\
             <div id=r2 style='display:table-row; height:60px'>\
             <div style='display:table-cell'></div></div></div>",
        ),
        100.0,
        &[
            ("w", &[[0.0, 0.0, 50.0, 100.0], [50.0, 0.0, 50.0, 20.0]]),
            ("r1", &[[0.0, 0.0, 20.0, 60.0]]),
            ("r2", &[[0.0, 60.0, 20.0, 40.0], [50.0, 0.0, 20.0, 20.0]]),
        ],
    );
    check(
        &columns(
            "<div style='display:flex; flex-direction:column'>\
             <div id=a style='height:60px'></div><div id=b style='height:60px'></div></div>",
        ),
        100.0,
        &[
            ("w", &[[0.0, 0.0, 50.0, 100.0], [50.0, 0.0, 50.0, 20.0]]),
            ("a", &[[0.0, 0.0, 50.0, 60.0]]),
            ("b", &[[0.0, 60.0, 50.0, 40.0], [50.0, 0.0, 50.0, 20.0]]),
        ],
    );
}

/// A size-contained caption that does not fit below an empty one moves to
/// the top of the next column with its table and wrapper, its 200px margin
/// truncated there, and leaves nothing of the wrapper in the first column.
#[test]
fn a_size_contained_caption_moves_its_table_to_the_next_column() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:150px; width:100px'>\
         <div id=g style='height:100px'></div>\
         <div id=w style='background:red'><div style='display:table'>\
         <div style='display:table-caption'></div>\
         <div id=c style='display:table-caption; margin-top:200px; contain:size; \
         width:50px; height:100px'></div></div></div></div>",
        150.0,
        &[
            ("g", &[[0.0, 0.0, 50.0, 100.0]]),
            ("w", &[[50.0, 0.0, 50.0, 100.0]]),
            ("c", &[[50.0, 0.0, 50.0, 100.0]]),
        ],
    );
}

/// What sized boxes in the cells and captions of a table hold past their
/// ends continues in the columns that the table reaches, with the table cut
/// at each column end.
#[test]
fn what_overflows_boxes_in_a_table_continues_in_its_columns() {
    check(
        "<div style='columns:4; column-gap:0; column-fill:auto; width:100px; height:100px'>\
         <div style='display:table; width:100%'>\
         <div style='display:table-caption; caption-side:bottom'>\
         <div id=cb style='width:25px; height:40px'></div></div>\
         <div style='display:table-footer-group'><div style='display:table-cell; vertical-align:top'>\
         <div id=f style='height:240px'></div></div></div>\
         <div style='display:table-caption'><div style='width:25px; height:40px'>\
         <div id=c1 style='height:220px'></div><div id=c2 style='height:60px'></div></div></div>\
         <div style='display:table-row-group'><div style='display:table-cell; vertical-align:top'>\
         <div style='height:40px'><div style='height:40px'></div>\
         <div id=r style='height:100px'></div></div></div></div>\
         <div style='display:table-header-group'><div style='display:table-cell; vertical-align:top'>\
         <div style='height:40px'><div id=h1 style='height:240px'></div>\
         <div id=h2 style='height:80px'></div></div></div></div></div></div>",
        100.0,
        &[
            ("cb", &[[75.0, 60.0, 25.0, 40.0]]),
            (
                "f",
                &[
                    [25.0, 20.0, 25.0, 80.0],
                    [50.0, 0.0, 25.0, 100.0],
                    [75.0, 0.0, 25.0, 60.0],
                ],
            ),
            (
                "c1",
                &[
                    [0.0, 0.0, 25.0, 100.0],
                    [25.0, 0.0, 25.0, 100.0],
                    [50.0, 0.0, 25.0, 20.0],
                ],
            ),
            ("c2", &[[50.0, 20.0, 25.0, 60.0]]),
            ("r", &[[25.0, 20.0, 25.0, 80.0], [50.0, 0.0, 25.0, 20.0]]),
            (
                "h1",
                &[
                    [0.0, 40.0, 25.0, 60.0],
                    [25.0, 0.0, 25.0, 100.0],
                    [50.0, 0.0, 25.0, 80.0],
                ],
            ),
            ("h2", &[[50.0, 80.0, 25.0, 20.0], [75.0, 0.0, 25.0, 60.0]]),
        ],
    );
}

/// A size-contained caption of a table in a padded wrapper moves to the next
/// column where it does not fit below the wrapper's padding and the caption
/// before it, and one below the table moves without the rows above it.
#[test]
fn a_size_contained_caption_that_does_not_fit_moves_to_the_next_column() {
    let columns = |inner: &str| {
        format!(
            "<div style='columns:2; gap:0; column-fill:auto; height:100px; width:100px'>\
             <div id=g style='height:20px'></div>{inner}</div>"
        )
    };
    check(
        &columns(
            "<div style='padding-top:30px'><div style='display:table'>\
             <div id=c1 style='display:table-caption; contain:size; height:30px; width:50px'></div>\
             <div id=c2 style='display:table-caption; contain:size; height:40px; width:50px'></div>\
             </div></div>",
        ),
        100.0,
        &[
            ("g", &[[0.0, 0.0, 50.0, 20.0]]),
            ("c1", &[[0.0, 50.0, 50.0, 30.0]]),
            ("c2", &[[50.0, 0.0, 50.0, 40.0]]),
        ],
    );
    check(
        &columns(
            "<div><div id=t style='display:table; border-spacing:0'>\
             <div id=r style='display:table-row; height:50px'>\
             <div style='display:table-cell; width:30px'></div></div>\
             <div id=c style='display:table-caption; caption-side:bottom; contain:size; \
             height:50px; width:50px'></div></div></div>",
        ),
        100.0,
        &[
            ("t", &[[0.0, 20.0, 50.0, 50.0]]),
            ("r", &[[0.0, 20.0, 50.0, 50.0]]),
            ("c", &[[50.0, 0.0, 50.0, 50.0]]),
        ],
    );
}

/// A table at the top of the columns whose size-contained caption follows
/// an empty one with a 200px margin: the column end breaks in the margin,
/// which is truncated, and the caption starts the next column.
#[test]
fn a_column_end_in_the_margin_of_a_caption_truncates_it() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:150px; width:100px'>\
         <div><div style='display:table'><div style='display:table-caption'></div>\
         <div id=c style='display:table-caption; margin-top:200px; contain:size; \
         width:50px; height:100px'></div></div></div></div>",
        150.0,
        &[("c", &[[50.0, 0.0, 50.0, 100.0]])],
    );
}

/// A size-contained caption that fits below an empty one stays in the
/// column with its table and wrapper.
#[test]
fn a_size_contained_caption_that_fits_stays_in_its_column() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:150px; width:100px'>\
         <div id=g style='height:50px'></div>\
         <div id=w><div id=t style='display:table'>\
         <div style='display:table-caption'></div>\
         <div id=c style='display:table-caption; margin-top:20px; contain:size; \
         width:50px; height:30px'></div></div></div></div>",
        150.0,
        &[
            ("g", &[[0.0, 0.0, 50.0, 50.0]]),
            ("w", &[[0.0, 50.0, 50.0, 50.0]]),
            ("c", &[[0.0, 70.0, 50.0, 30.0]]),
        ],
    );
}

/// A size-contained block that a column end in its margin moves to the next
/// column starts at the top there, its margin truncated, in a block of a
/// column flex container.
#[test]
fn a_block_in_a_flex_item_moved_at_a_break_loses_its_margin() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:150px; width:100px'>\
         <div style='display:flex; flex-direction:column'><div>\
         <div id=a style='height:100px'></div>\
         <div id=b style='margin-top:200px; contain:size; height:100px'></div>\
         </div></div></div>",
        150.0,
        &[
            ("a", &[[0.0, 0.0, 50.0, 100.0]]),
            ("b", &[[50.0, 0.0, 50.0, 100.0]]),
        ],
    );
}

/// A wrapped flex container that its item overflows does not slice, and the
/// item shows whole past it in the first column.
#[test]
fn a_wrapped_container_that_its_item_overflows_stays_whole() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:100px; width:100px'>\
         <div id=w><div id=f style='display:flex; height:50px'>\
         <div id=i style='height:100px; width:20px'></div></div></div></div>",
        100.0,
        &[("i", &[[0.0, 0.0, 20.0, 100.0]])],
    );
}

/// A size-contained item of a wrapped column flex container that does not
/// fit moves to the next column, which the container continues into.
#[test]
fn a_size_contained_item_of_a_wrapped_container_moves_to_the_next_column() {
    check(
        "<div style='columns:2; gap:0; column-fill:auto; height:100px; width:100px'>\
         <div id=g style='height:50px'></div>\
         <div id=w><div id=f style='display:flex; flex-direction:column'>\
         <div id=a style='height:20px'></div>\
         <div id=b style='contain:size; height:40px'></div></div></div></div>",
        100.0,
        &[
            ("w", &[[0.0, 50.0, 50.0, 50.0], [50.0, 0.0, 50.0, 40.0]]),
            ("f", &[[0.0, 50.0, 50.0, 50.0], [50.0, 0.0, 50.0, 40.0]]),
            ("a", &[[0.0, 50.0, 50.0, 20.0]]),
            ("b", &[[50.0, 0.0, 50.0, 40.0]]),
        ],
    );
}
