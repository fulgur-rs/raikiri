//! The columns of a table in a vertical writing mode stack along its physical
//! height. Each column is as high as the cells that start in it ask; a cell
//! that spans several columns shares its height among them instead of asking
//! it of each one; a table with a height of its own shares that height among
//! its columns in proportion to what they ask.
//!
//! The expected boxes are the ones Chromium computes for the same markup in an
//! 800px by 600px viewport, with the body margin of 8px and a font of 10px
//! Ahem: each is an element's left, top, width and height. Where the rows of a
//! table are several, only the top and the height are compared: how wide the
//! rows are is a separate matter.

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
    page.fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some(id))
        .map(|fragment| {
            let rect = fragment.rect();
            [rect.x, rect.y, rect.width, rect.height]
        })
        .unwrap_or_else(|| panic!("no fragment for #{id} in {body}"))
}

/// Layout units are 1/64px; allow a little more for the 32-bit sums.
const TOLERANCE: f32 = 0.04;

fn close(found: f32, want: f32) -> bool {
    (found - want).abs() <= TOLERANCE
}

/// Compares the boxes of the elements `expected` names, reporting every
/// mismatch at once.
fn check(label: &str, markup: &str, expected: &[(&str, [f32; 4])]) -> Vec<String> {
    let mut mismatches = Vec::new();
    for (id, want) in expected {
        let found = border_box(markup, id);
        if !found.iter().zip(want).all(|(&got, &want)| close(got, want)) {
            mismatches.push(format!(
                "{label}: #{id} is {found:?}, expected {want:?} (left, top, width, height)"
            ));
        }
    }
    mismatches
}

/// Compares the top and the height of the elements `expected` names.
fn check_extent(label: &str, markup: &str, expected: &[(&str, f32, f32)]) -> Vec<String> {
    let mut mismatches = Vec::new();
    for &(id, top, height) in expected {
        let found = border_box(markup, id);
        if !close(found[1], top) || !close(found[3], height) {
            mismatches.push(format!(
                "{label}: #{id} is at {} and {} high, expected {top} and {height}",
                found[1], found[3]
            ));
        }
    }
    mismatches
}

const MODES: [&str; 2] = ["vertical-rl", "vertical-lr"];

/// A `<table>` in `mode` with the rows `rows`, whose cells have no padding
/// unless they say so.
fn table_element(mode: &str, spacing: &str, rows: &str) -> String {
    format!("<table id=t style='writing-mode: {mode}; border-spacing: {spacing}'>{rows}</table>")
}

/// A cell `id` of the width and height, holding `text`.
fn td(id: &str, attrs: &str, size: [u32; 2], padding: &str, text: &str) -> String {
    format!(
        "<td id={id} {attrs} style='width: {}px; height: {}px; padding: {padding}'>{text}</td>",
        size[0], size[1]
    )
}

/// A table of `display: table` boxes in `mode` with the style `style`, holding
/// one row of cells of the sizes `cells`: the cells `c` and `d`, each with
/// a block `pc` and `pd` of text.
fn table_boxes(mode: &str, style: &str, cells: &[(&str, [u32; 2])]) -> String {
    let cells: String = cells
        .iter()
        .map(|(id, size)| {
            format!(
                "<div id={id} style='display: table-cell; width: {}px; height: {}px'>\
                 <div id=p{id}>x</div></div>",
                size[0], size[1]
            )
        })
        .collect();
    format!(
        "<div id=t style='display: table; writing-mode: {mode}; {style}'>\
         <div id=r style='display: table-row'>{cells}</div></div>"
    )
}

#[test]
fn a_cell_spanning_columns_keeps_the_height_it_states() {
    let mut mismatches = Vec::new();
    for mode in MODES {
        // The height of 80px is shared by two columns, and 60px by three.
        let two = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}</tr>",
                td("c", "colspan=2", [60, 80], "0", "<div id=p>x</div>")
            ),
        );
        mismatches.extend(check(
            &format!("{mode}, two columns"),
            &two,
            &[
                ("t", [8.0, 8.0, 60.0, 80.0]),
                ("c", [8.0, 8.0, 60.0, 80.0]),
                ("p", [33.0, 8.0, 10.0, 80.0]),
            ],
        ));
        let three = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}</tr>",
                td("c", "colspan=3", [90, 60], "0", "<div id=p>x</div>")
            ),
        );
        mismatches.extend(check(
            &format!("{mode}, three columns"),
            &three,
            &[
                ("t", [8.0, 8.0, 90.0, 60.0]),
                ("c", [8.0, 8.0, 90.0, 60.0]),
                ("p", [48.0, 8.0, 10.0, 60.0]),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_cell_spanning_columns_leaves_out_the_spacing_padding_and_neighbours() {
    let mut mismatches = Vec::new();
    for mode in MODES {
        // A cell of 30px beside the spanned columns adds a column of its own.
        let beside = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}{}</tr>",
                td("c", "colspan=2", [60, 80], "0", "x"),
                td("d", "", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check(
            &format!("{mode}, a cell beside it"),
            &beside,
            &[
                ("t", [8.0, 8.0, 60.0, 110.0]),
                ("c", [8.0, 8.0, 60.0, 80.0]),
                ("d", [8.0, 88.0, 60.0, 30.0]),
            ],
        ));
        // The spacing between the two columns is not part of the 80px, and
        // the spacing around them is.
        let spaced = table_element(
            mode,
            "6px",
            &format!("<tr id=r>{}</tr>", td("c", "colspan=2", [60, 80], "0", "x")),
        );
        mismatches.extend(check(
            &format!("{mode}, spacing"),
            &spaced,
            &[
                ("t", [8.0, 8.0, 72.0, 92.0]),
                ("c", [14.0, 14.0, 60.0, 80.0]),
            ],
        ));
        // The first of two spacings is along the inline axis, the height of
        // the table: it is the gap between the columns and around them.
        let uneven = table_element(
            mode,
            "6px 4px",
            &format!(
                "<tr id=r>{}{}</tr>",
                td("c", "colspan=2", [60, 80], "0", "x"),
                td("d", "", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check(
            &format!("{mode}, uneven spacing"),
            &uneven,
            &[
                ("t", [8.0, 8.0, 68.0, 128.0]),
                ("c", [12.0, 14.0, 60.0, 80.0]),
                ("d", [12.0, 100.0, 60.0, 30.0]),
            ],
        ));
        // The padding of the cell is added to its size once.
        let padded = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}</tr>",
                td("c", "colspan=2", [60, 80], "3px 5px", "x")
            ),
        );
        mismatches.extend(check(
            &format!("{mode}, padding"),
            &padded,
            &[("t", [8.0, 8.0, 70.0, 86.0]), ("c", [8.0, 8.0, 70.0, 86.0])],
        ));
        // A cell with no size of its own is as high as its text.
        let text = table_element(
            mode,
            "0",
            "<tr id=r><td id=c colspan=2 style='padding: 0'>xxxxxxxx</td></tr>",
        );
        mismatches.extend(check(
            &format!("{mode}, text only"),
            &text,
            &[("t", [8.0, 8.0, 10.0, 80.0]), ("c", [8.0, 8.0, 10.0, 80.0])],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_table_with_several_rows_stacks_the_tallest_cell_of_each_column() {
    let mut mismatches = Vec::new();
    for mode in MODES {
        // Two columns: 60px by 50px and 40px by 50px in the first, 30px by
        // 20px in the second.
        let columns = format!(
            "<div id=t style='display: table; writing-mode: {mode}'>\
             <div id=r1 style='display: table-row'>\
             <div id=c1 style='display: table-cell; width: 60px; height: 50px'>\
             <div id=p>x</div></div>\
             <div id=c3 style='display: table-cell; width: 30px; height: 20px'>\
             <div id=p3>z</div></div></div>\
             <div id=r2 style='display: table-row'>\
             <div id=c2 style='display: table-cell; width: 40px; height: 50px'>\
             <div id=q>y</div></div></div></div>"
        );
        mismatches.extend(check_extent(
            &format!("{mode}, columns"),
            &columns,
            &[
                ("t", 8.0, 70.0),
                ("c1", 8.0, 50.0),
                ("c2", 8.0, 50.0),
                ("c3", 58.0, 20.0),
            ],
        ));
        // The cell of the second row spans both columns, which are 20px and
        // 30px high without it: it takes the 40px it lacks in proportion.
        let grown = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}{}</tr><tr id=r2>{}</tr>",
                td("c", "", [60, 20], "0", "x"),
                td("e", "", [60, 30], "0", "z"),
                td("d", "colspan=2", [40, 90], "0", "y")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, a spanning cell asks more"),
            &grown,
            &[
                ("t", 8.0, 90.0),
                ("c", 8.0, 36.0),
                ("e", 44.0, 54.0),
                ("d", 8.0, 90.0),
            ],
        ));
        // It asks no more than they have: the columns stay as they are.
        let fit = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}{}</tr><tr id=r2>{}</tr>",
                td("c", "", [60, 50], "0", "x"),
                td("e", "", [60, 50], "0", "z"),
                td("d", "colspan=2", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, a spanning cell asks less"),
            &fit,
            &[
                ("t", 8.0, 100.0),
                ("c", 8.0, 50.0),
                ("e", 58.0, 50.0),
                ("d", 8.0, 100.0),
            ],
        ));
        // A cell that spans two rows stays in its column: the columns are
        // as high as the cells in them, whatever the rows are.
        for (label, tall, wide, expected) in [
            (
                "a cell spanning rows",
                [60, 80],
                [40, 30],
                [("t", 8.0, 110.0), ("c", 8.0, 80.0), ("d", 88.0, 30.0)],
            ),
            (
                "a short cell spanning rows",
                [60, 20],
                [40, 50],
                [("t", 8.0, 70.0), ("c", 8.0, 20.0), ("d", 28.0, 50.0)],
            ),
        ] {
            let rows = table_element(
                mode,
                "0",
                &format!(
                    "<tr id=r>{}{}</tr><tr>{}</tr>",
                    td("c", "rowspan=2", tall, "0", "x"),
                    td("d", "", wide, "0", "y"),
                    td("e", "", wide, "0", "z")
                ),
            );
            let mut expected = expected.to_vec();
            expected.push(("e", expected[2].1, expected[2].2));
            mismatches.extend(check_extent(&format!("{mode}, {label}"), &rows, &expected));
        }
        // A spanning cell inside another: the narrower one settles first.
        let nested = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r>{}{}{}</tr><tr id=r2>{}{}</tr><tr id=r3>{}</tr>",
                td("c", "", [60, 10], "0", "x"),
                td("e", "", [60, 10], "0", "z"),
                td("f", "", [60, 10], "0", "w"),
                td("d", "colspan=2", [40, 50], "0", "y"),
                td("g", "", [40, 10], "0", "v"),
                td("h", "colspan=3", [40, 90], "0", "u")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, spanning cells inside each other"),
            &nested,
            &[
                ("t", 8.0, 90.0),
                ("c", 8.0, 37.5),
                ("e", 45.5, 37.5),
                ("f", 83.0, 15.0),
                ("d", 8.0, 75.0),
                ("g", 83.0, 15.0),
                ("h", 8.0, 90.0),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_table_height_is_shared_by_the_columns_in_proportion_to_their_heights() {
    let cells = [("c", [60, 50]), ("d", [60, 30])];
    let mut mismatches = Vec::new();
    for mode in MODES {
        // 200px for columns of 50px and 30px: 125px and 75px.
        for (label, style) in [
            ("height", "height: 200px"),
            ("min-height", "min-height: 200px"),
        ] {
            mismatches.extend(check(
                &format!("{mode}, {label}"),
                &table_boxes(mode, style, &cells),
                &[
                    ("t", [8.0, 8.0, 60.0, 200.0]),
                    ("c", [8.0, 8.0, 60.0, 125.0]),
                    ("d", [8.0, 133.0, 60.0, 75.0]),
                ],
            ));
        }
        // The spacing around and between the columns is part of the 200px.
        mismatches.extend(check(
            &format!("{mode}, height with spacing"),
            &table_boxes(mode, "height: 200px; border-spacing: 6px", &cells),
            &[
                ("t", [8.0, 8.0, 72.0, 200.0]),
                ("c", [14.0, 14.0, 60.0, 113.75]),
                ("d", [14.0, 133.75, 60.0, 68.25]),
            ],
        ));
        // Three columns: the spacing between them and around them is part of
        // the 200px, and the padding and the border of the table are not.
        let three = [("c", [60, 50]), ("d", [60, 30]), ("e", [60, 20])];
        mismatches.extend(check(
            &format!("{mode}, three columns with spacing"),
            &table_boxes(mode, "height: 200px; border-spacing: 6px", &three),
            &[
                ("t", [8.0, 8.0, 72.0, 200.0]),
                ("c", [14.0, 14.0, 60.0, 88.0]),
                ("d", [14.0, 108.0, 60.0, 52.8]),
                ("e", [14.0, 166.8, 60.0, 35.2]),
            ],
        ));
        mismatches.extend(check(
            &format!("{mode}, three columns with spacing, padding and border"),
            &table_boxes(
                mode,
                "height: 200px; border-spacing: 6px; padding: 3px; border: 2px solid black",
                &three,
            ),
            &[
                ("t", [8.0, 8.0, 82.0, 200.0]),
                ("c", [19.0, 19.0, 60.0, 83.0]),
                ("d", [19.0, 108.0, 60.0, 49.8]),
                ("e", [19.0, 163.8, 60.0, 33.2]),
            ],
        ));
        // The padding and the border of the table are outside the columns.
        mismatches.extend(check(
            &format!("{mode}, padding and border"),
            &table_boxes(mode, "padding: 3px; border: 2px solid black", &cells),
            &[
                ("t", [8.0, 8.0, 70.0, 90.0]),
                ("c", [13.0, 13.0, 60.0, 50.0]),
                ("d", [13.0, 63.0, 60.0, 30.0]),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn the_height_of_a_row_does_not_stretch_the_columns() {
    let mut mismatches = Vec::new();
    for mode in MODES {
        let one = table_boxes(mode, "", &[("c", [60, 50])]).replace(
            "id=r style='display: table-row'",
            "id=r style='display: table-row; height: 100px'",
        );
        mismatches.extend(check(
            &format!("{mode}, one column"),
            &one,
            &[("t", [8.0, 8.0, 60.0, 50.0]), ("c", [8.0, 8.0, 60.0, 50.0])],
        ));
        let two = table_boxes(mode, "", &[("c", [60, 50]), ("d", [60, 30])]).replace(
            "id=r style='display: table-row'",
            "id=r style='display: table-row; height: 100px'",
        );
        mismatches.extend(check(
            &format!("{mode}, two columns"),
            &two,
            &[
                ("t", [8.0, 8.0, 60.0, 80.0]),
                ("c", [8.0, 8.0, 60.0, 50.0]),
                ("d", [8.0, 58.0, 60.0, 30.0]),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// A table in `mode` with one row of a vertical cell `c` (60px by 50px) and a
/// horizontal cell `d` (60px wide, `height` high) aligned by `align` and holding
/// `content`, in the order the cells are in `first`.
fn mixed_row(mode: &str, first: &str, height: u32, align: &str, content: &str) -> String {
    let vertical = "<div id=c style='display: table-cell; width: 60px; height: 50px'>\
                    <div id=pc>x</div></div>";
    let horizontal = format!(
        "<div id=d style='display: table-cell; writing-mode: horizontal-tb; width: 60px; \
         height: {height}px; vertical-align: {align}'>{content}</div>"
    );
    let (one, two) = if first == "d" {
        (horizontal.as_str(), vertical)
    } else {
        (vertical, horizontal.as_str())
    };
    format!(
        "<div id=t style='display: table; writing-mode: {mode}'>\
         <div id=r style='display: table-row'>{one}{two}</div></div>"
    )
}

#[test]
fn a_horizontal_cell_in_a_vertical_table_aligns_in_the_height_of_its_column() {
    let square = "<div id=pd style='width: 20px; height: 20px'></div>";
    let mut mismatches = Vec::new();
    for mode in MODES {
        // The column of `d` is 30px high next to a column of 50px: the room
        // around a block of 20px is 10px, not the 30px of the row.
        for (align, top) in [
            ("baseline", 58.0),
            ("top", 58.0),
            ("middle", 63.0),
            ("bottom", 68.0),
        ] {
            mismatches.extend(check(
                &format!("{mode}, {align}"),
                &mixed_row(mode, "c", 30, align, square),
                &[
                    ("t", [8.0, 8.0, 60.0, 80.0]),
                    ("d", [8.0, 58.0, 60.0, 30.0]),
                    ("pd", [8.0, top, 20.0, 20.0]),
                ],
            ));
        }
        // Content higher than the cell makes the column as high as itself: no
        // room is left to spread, whichever side it is aligned to.
        let tall = "<div id=pd style='width: 20px; height: 40px'></div>";
        for align in ["middle", "bottom"] {
            mismatches.extend(check(
                &format!("{mode}, content of 40px, {align}"),
                &mixed_row(mode, "c", 30, align, tall),
                &[
                    ("t", [8.0, 8.0, 60.0, 90.0]),
                    ("d", [8.0, 58.0, 60.0, 40.0]),
                    ("pd", [8.0, 58.0, 20.0, 40.0]),
                ],
            ));
        }
        // A cell with nothing in it keeps its column, aligned by any side.
        for align in ["baseline", "middle"] {
            mismatches.extend(check(
                &format!("{mode}, empty, {align}"),
                &mixed_row(mode, "c", 30, align, ""),
                &[
                    ("t", [8.0, 8.0, 60.0, 80.0]),
                    ("d", [8.0, 58.0, 60.0, 30.0]),
                ],
            ));
        }
        // It comes first: its column is the first 30px.
        mismatches.extend(check(
            &format!("{mode}, first"),
            &mixed_row(mode, "d", 30, "middle", square),
            &[
                ("d", [8.0, 8.0, 60.0, 30.0]),
                ("pd", [8.0, 13.0, 20.0, 20.0]),
                ("c", [8.0, 38.0, 60.0, 50.0]),
            ],
        ));
        // Text: its line is 10px high.
        mismatches.extend(check(
            &format!("{mode}, text"),
            &mixed_row(mode, "c", 30, "middle", "<div id=pd>x</div>"),
            &[("pd", [8.0, 68.0, 60.0, 10.0])],
        ));
        // Alone, its column is as high as the row and nothing changes.
        let alone = format!(
            "<div id=t style='display: table; writing-mode: {mode}'>\
             <div id=r style='display: table-row'>\
             <div id=d style='display: table-cell; writing-mode: horizontal-tb; width: 60px; \
             height: 50px; vertical-align: middle'>{square}</div></div></div>"
        );
        mismatches.extend(check(
            &format!("{mode}, alone"),
            &alone,
            &[
                ("d", [8.0, 8.0, 60.0, 50.0]),
                ("pd", [8.0, 23.0, 20.0, 20.0]),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// Like [`mixed_row`], with the horizontal cell holding a block `pd` of 20px
/// that is `percent` high, and the table styled by `style`.
fn mixed_row_with_percent(
    mode: &str,
    first: &str,
    height: u32,
    align: &str,
    style: &str,
    percent: &str,
) -> String {
    mixed_row(
        mode,
        first,
        height,
        align,
        &format!("<div id=pd style='width: 20px; height: {percent}'></div>"),
    )
    .replacen("display: table;", &format!("display: table; {style};"), 1)
}

#[test]
fn a_horizontal_cell_lays_out_percentage_heights_at_the_height_of_its_column() {
    let mut mismatches = Vec::new();
    for mode in MODES {
        // 50% of the 30px of the column, not of the 50px of the row.
        for (align, top) in [("top", 58.0), ("middle", 65.5), ("bottom", 73.0)] {
            mismatches.extend(check(
                &format!("{mode}, 50%, {align}"),
                &mixed_row_with_percent(mode, "c", 30, align, "", "50%"),
                &[
                    ("d", [8.0, 58.0, 60.0, 30.0]),
                    ("pd", [8.0, top, 20.0, 15.0]),
                ],
            ));
        }
        mismatches.extend(check(
            &format!("{mode}, 100%"),
            &mixed_row_with_percent(mode, "c", 30, "middle", "", "100%"),
            &[("pd", [8.0, 58.0, 20.0, 30.0])],
        ));
        mismatches.extend(check(
            &format!("{mode}, 50%, first"),
            &mixed_row_with_percent(mode, "d", 30, "middle", "", "50%"),
            &[
                ("d", [8.0, 8.0, 60.0, 30.0]),
                ("pd", [8.0, 15.5, 20.0, 15.0]),
                ("c", [8.0, 38.0, 60.0, 50.0]),
            ],
        ));
        // A table with a height shares it, 125px and 75px for the columns.
        for (align, top) in [("top", 133.0), ("middle", 151.75)] {
            mismatches.extend(check(
                &format!("{mode}, 50% in a table of 200px, {align}"),
                &mixed_row_with_percent(mode, "c", 30, align, "height: 200px", "50%"),
                &[
                    ("d", [8.0, 133.0, 60.0, 75.0]),
                    ("pd", [8.0, top, 20.0, 37.5]),
                ],
            ));
        }
        // A cell with no height of its own gives its child nothing to resolve
        // the percentage against.
        mismatches.extend(check(
            &format!("{mode}, 50% of a cell with no height"),
            &mixed_row_with_percent(mode, "c", 0, "middle", "", "50%"),
            &[
                ("t", [8.0, 8.0, 60.0, 50.0]),
                ("d", [8.0, 58.0, 60.0, 0.0]),
                ("pd", [8.0, 58.0, 20.0, 0.0]),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_collapsed_row_still_sets_the_height_of_its_columns() {
    // `visibility: collapse` takes a row out of the block direction, the
    // width of a vertical table, and leaves the heights of its cells, which
    // are along the inline direction, in the columns.
    let mut mismatches = Vec::new();
    for mode in MODES {
        let first = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r style='visibility: collapse'>{}</tr><tr id=r2>{}</tr>",
                td("c", "", [60, 80], "0", "x"),
                td("d", "", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, the first row collapsed"),
            &first,
            &[("t", 8.0, 80.0), ("c", 8.0, 80.0), ("d", 8.0, 80.0)],
        ));
        let columns = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r style='visibility: collapse'>{}{}</tr><tr id=r2>{}</tr>",
                td("c", "", [60, 80], "0", "x"),
                td("e", "", [60, 20], "0", "z"),
                td("d", "", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, two columns in a collapsed row"),
            &columns,
            &[
                ("t", 8.0, 100.0),
                ("c", 8.0, 80.0),
                ("e", 88.0, 20.0),
                ("d", 8.0, 80.0),
            ],
        ));
        // The same holds for cells in the horizontal writing mode, which have
        // no room to align in a row that takes no width.
        let horizontal = |id: &str, size: [u32; 2], text: &str| {
            td(id, "", size, "0", text).replace("style='", "style='writing-mode: horizontal-tb; ")
        };
        let horizontal_cells = table_element(
            mode,
            "0",
            &format!(
                "<tr id=r style='visibility: collapse'>{}{}</tr><tr id=r2>{}</tr>",
                horizontal("c", [60, 80], "x"),
                horizontal("e", [60, 20], "z"),
                td("d", "", [40, 30], "0", "y")
            ),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, horizontal cells in a collapsed row"),
            &horizontal_cells,
            &[
                ("t", 8.0, 100.0),
                ("c", 8.0, 80.0),
                ("e", 88.0, 20.0),
                ("d", 8.0, 80.0),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// Rows of cells `c<row><column>` of the sizes `grid` gives, without padding.
fn grid_rows(grid: &[&[[u32; 2]]]) -> String {
    grid.iter()
        .enumerate()
        .map(|(row, cells)| {
            let cells: String = cells
                .iter()
                .enumerate()
                .map(|(column, size)| td(&format!("c{row}{column}"), "", *size, "0", "x"))
                .collect();
            format!("<tr>{cells}</tr>")
        })
        .collect()
}

#[test]
fn a_table_height_covers_the_spacing_of_every_row() {
    // The rows of a vertical table run along its width, so the spacing between
    // them is none of the height: the columns stacked along the height have
    // the 200px of the table less their own spacing, however many rows the
    // table has.
    let mut mismatches = Vec::new();
    for mode in MODES {
        for (label, style) in [
            ("height", "height: 200px"),
            ("min-height", "min-height: 200px"),
        ] {
            let two_rows = table_element(
                mode,
                &format!("6px; {style}"),
                &grid_rows(&[&[[60, 20]], &[[60, 20]]]),
            );
            mismatches.extend(check_extent(
                &format!("{mode}, two rows, {label}"),
                &two_rows,
                &[
                    ("t", 8.0, 200.0),
                    ("c00", 14.0, 188.0),
                    ("c10", 14.0, 188.0),
                ],
            ));
            let three_rows = table_element(
                mode,
                &format!("4px; {style}"),
                &grid_rows(&[&[[60, 20]], &[[60, 20]], &[[60, 20]]]),
            );
            mismatches.extend(check_extent(
                &format!("{mode}, three rows, {label}"),
                &three_rows,
                &[
                    ("t", 8.0, 200.0),
                    ("c00", 12.0, 192.0),
                    ("c10", 12.0, 192.0),
                    ("c20", 12.0, 192.0),
                ],
            ));
            // Two columns of 30px and 40px share the 182px that is left.
            let two_columns = table_element(
                mode,
                &format!("6px; {style}"),
                &grid_rows(&[&[[60, 20], [60, 40]], &[[60, 30], [60, 10]]]),
            );
            mismatches.extend(check_extent(
                &format!("{mode}, two rows and two columns, {label}"),
                &two_columns,
                &[
                    ("t", 8.0, 200.0),
                    ("c00", 14.0, 78.0),
                    ("c01", 98.0, 104.0),
                    ("c10", 14.0, 78.0),
                    ("c11", 98.0, 104.0),
                ],
            ));
        }
        // The padding and the border of the table are outside the 200px of its
        // `min-height` only when the box is sized by the content.
        let padded = table_element(
            mode,
            "2px; min-height: 200px; padding: 3px; border: 2px solid black",
            &grid_rows(&[
                &[[60, 20], [60, 40]],
                &[[60, 30], [60, 10]],
                &[[60, 5], [60, 5]],
            ]),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, three rows with padding and border"),
            &padded,
            &[
                ("t", 8.0, 200.0),
                ("c00", 15.0, 78.84),
                ("c01", 95.84, 105.16),
                ("c20", 15.0, 78.84),
                ("c21", 95.84, 105.16),
            ],
        ));
        // Rows that are together higher than the table do not make the
        // columns higher: the columns are as high as their tallest cell, and
        // the table is as high as it states.
        let crowded = table_element(
            mode,
            "0; height: 30px",
            &grid_rows(&[&[[60, 20]], &[[60, 20]]]),
        );
        mismatches.extend(check_extent(
            &format!("{mode}, rows higher than the table"),
            &crowded,
            &[("t", 8.0, 30.0), ("c00", 8.0, 30.0), ("c10", 8.0, 30.0)],
        ));
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn columns_of_no_height_keep_their_cells_at_no_height() {
    // The height of a row does not reach the columns, so cells that state none
    // make columns of no height, and the cells follow, with the spacing around
    // and between the columns, however high the row states it is.
    let horizontal = |id: &str, size: [u32; 2]| {
        td(id, "", size, "0", "").replace("style='", "style='writing-mode: horizontal-tb; ")
    };
    let mut mismatches = Vec::new();
    for mode in MODES {
        for (spacing, first, second) in [("0", 8.0, 8.0), ("6px", 14.0, 20.0)] {
            let height = if spacing == "0" { 0.0 } else { 12.0 };
            let table_height = height + if spacing == "0" { 0.0 } else { 6.0 };
            for (label, cell) in [
                ("a vertical cell", td("c", "", [0, 0], "0", "")),
                ("a horizontal cell", horizontal("c", [0, 0])),
            ] {
                let one = table_element(
                    mode,
                    spacing,
                    &format!("<tr id=r style='height: 100px'>{cell}</tr>"),
                );
                mismatches.extend(check_extent(
                    &format!("{mode}, {label}, spacing {spacing}"),
                    &one,
                    &[("t", 8.0, height), ("c", first, 0.0)],
                ));
            }
            let two = table_element(
                mode,
                spacing,
                &format!(
                    "<tr id=r style='height: 100px'>{}{}</tr>",
                    td("c", "", [0, 0], "0", ""),
                    td("d", "", [0, 0], "0", "")
                ),
            );
            mismatches.extend(check_extent(
                &format!("{mode}, two columns, spacing {spacing}"),
                &two,
                &[
                    ("t", 8.0, table_height),
                    ("c", first, 0.0),
                    ("d", second, 0.0),
                ],
            ));
            let rows = table_element(
                mode,
                spacing,
                &format!(
                    "<tr id=r style='height: 100px'>{}</tr><tr id=r2>{}</tr>",
                    td("c", "", [20, 0], "0", ""),
                    td("d", "", [20, 0], "0", "")
                ),
            );
            mismatches.extend(check_extent(
                &format!("{mode}, two rows, spacing {spacing}"),
                &rows,
                &[("t", 8.0, height), ("c", first, 0.0), ("d", first, 0.0)],
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// A cell of a table of spanning cells: its id, the columns it spans, and the
/// height it states, if any.
type Spanning = (&'static str, u32, Option<u32>);

/// A table in `mode` of rows of the cells `rows` gives: each is 40px wide
/// with no padding and holds one letter.
fn spanning_table(mode: &str, rows: &[&[Spanning]]) -> String {
    let rows: String = rows
        .iter()
        .map(|cells| {
            let cells: String = cells
                .iter()
                .map(|&(id, span, height)| {
                    let height = height.map_or(String::new(), |h| format!("; height: {h}px"));
                    format!(
                        "<td id={id} colspan={span} style='padding: 0; width: 40px{height}'>x</td>"
                    )
                })
                .collect();
            format!("<tr>{cells}</tr>")
        })
        .collect();
    table_element(mode, "0", &rows)
}

/// Checks the top and the height of the elements `expected` names in both
/// modes, each counted from the top of the table.
fn check_spanning(label: &str, rows: &[&[Spanning]], expected: &[(&str, f32, f32)]) -> Vec<String> {
    let expected: Vec<(&str, f32, f32)> = expected
        .iter()
        .map(|&(id, top, height)| (id, 8.0 + top, height))
        .collect();
    MODES
        .into_iter()
        .flat_map(|mode| {
            check_extent(
                &format!("{mode}, {label}"),
                &spanning_table(mode, rows),
                &expected,
            )
        })
        .collect()
}

#[test]
fn a_spanning_cell_asks_the_columns_that_state_no_height_first() {
    let mut mismatches = Vec::new();
    // The cells in the first and the third column state a height of nothing,
    // and each of the two spanning cells asks 100px. The column between them,
    // which no cell starts in, takes all that is missing: the two columns at
    // the ends are not stretched.
    mismatches.extend(check(
        "vertical-rl, a column no cell starts in",
        "<table id=t style='writing-mode: vertical-rl; border-spacing: 0'>\
         <tr><td id=c colspan=2 style='padding: 0; width: 60px; height: 100px'>x</td>\
         <td id=e style='padding: 0; width: 60px; height: 0px'>z</td></tr>\
         <tr><td id=g style='padding: 0; width: 40px; height: 0px'>v</td>\
         <td id=d colspan=2 style='padding: 0; width: 40px; height: 100px'>y</td></tr></table>",
        &[
            ("t", [8.0, 8.0, 100.0, 110.0]),
            ("c", [48.0, 8.0, 60.0, 100.0]),
            ("e", [48.0, 108.0, 60.0, 10.0]),
            ("g", [8.0, 8.0, 40.0, 10.0]),
            ("d", [8.0, 18.0, 40.0, 100.0]),
        ],
    ));
    // Only one of the two cells states its height: the other column is
    // stretched with the one between them in proportion to its height.
    mismatches.extend(check_spanning(
        "the cell of one end states a height",
        &[
            &[("c", 2, Some(100)), ("e", 1, None)],
            &[("g", 1, Some(0)), ("d", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 110.0),
            ("c", 0.0, 100.0),
            ("e", 100.0, 10.0),
            ("g", 0.0, 10.0),
            ("d", 10.0, 100.0),
        ],
    ));
    // Neither does: the columns at the ends take what is missing in
    // proportion to their heights, and the one between them has none to take.
    mismatches.extend(check_spanning(
        "no cell states a height",
        &[
            &[("c", 2, Some(100)), ("e", 1, None)],
            &[("g", 1, None), ("d", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 200.0),
            ("c", 0.0, 100.0),
            ("e", 100.0, 100.0),
            ("g", 0.0, 100.0),
            ("d", 100.0, 100.0),
        ],
    ));
    // A column that states a height keeps it, and the other one takes the rest.
    mismatches.extend(check_spanning(
        "the first column states a height",
        &[
            &[("c", 2, Some(100))],
            &[("a", 1, Some(20)), ("b", 1, None)],
        ],
        &[
            ("t", 0.0, 100.0),
            ("a", 0.0, 20.0),
            ("b", 20.0, 80.0),
            ("c", 0.0, 100.0),
        ],
    ));
    mismatches.extend(check_spanning(
        "the second column states a height",
        &[
            &[("c", 2, Some(100))],
            &[("a", 1, None), ("b", 1, Some(20))],
        ],
        &[("t", 0.0, 100.0), ("a", 0.0, 80.0), ("b", 80.0, 20.0)],
    ));
    // Three columns, of which one or two state a height.
    mismatches.extend(check_spanning(
        "three columns, two state a height",
        &[
            &[("c", 3, Some(90))],
            &[("a", 1, Some(10)), ("b", 1, Some(10)), ("d", 1, None)],
        ],
        &[
            ("t", 0.0, 90.0),
            ("a", 0.0, 10.0),
            ("b", 10.0, 10.0),
            ("d", 20.0, 70.0),
        ],
    ));
    mismatches.extend(check_spanning(
        "three columns, one has a cell of a height",
        &[
            &[("c", 3, Some(120))],
            &[("a", 1, Some(10)), ("b", 1, None)],
        ],
        &[("t", 0.0, 120.0), ("a", 0.0, 10.0), ("b", 10.0, 110.0)],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn columns_that_state_no_height_share_a_spanning_cell_in_proportion() {
    let mut mismatches = Vec::new();
    // Neither column states a height: they are even, or follow their text.
    mismatches.extend(check_spanning(
        "two even columns",
        &[&[("c", 2, Some(100))], &[("a", 1, None), ("b", 1, None)]],
        &[("t", 0.0, 100.0), ("a", 0.0, 50.0), ("b", 50.0, 50.0)],
    ));
    let rows = |text: &str| {
        format!(
            "<tr><td id=c colspan=2 style='padding: 0; width: 40px; height: 100px'>x</td></tr>\
             <tr><td id=a style='padding: 0; width: 40px'>{text}</td>\
             <td id=b style='padding: 0; width: 40px'>x</td></tr>"
        )
    };
    mismatches.extend(check_extent(
        "vertical-rl, a column of more text",
        &table_element("vertical-rl", "0", &rows("xxxxx")),
        &[
            ("t", 8.0, 100.0),
            ("a", 8.0, 83.328125),
            ("b", 91.328125, 16.671875),
        ],
    ));
    // Cells of no content take their part just the same.
    mismatches.extend(check_extent(
        "vertical-rl, empty cells",
        &table_element(
            "vertical-rl",
            "0",
            "<tr><td id=c colspan=2 style='padding: 0; width: 40px; height: 100px'></td></tr>\
             <tr><td id=a style='padding: 0; width: 40px'></td>\
             <td id=b style='padding: 0; width: 40px'></td></tr>",
        ),
        &[("t", 8.0, 100.0), ("a", 8.0, 50.0), ("b", 58.0, 50.0)],
    ));
    // A spanning cell that states no height asks what its text does.
    mismatches.extend(check_extent(
        "vertical-rl, a spanning cell of text",
        &table_element(
            "vertical-rl",
            "0",
            "<tr><td id=c colspan=2 style='padding: 0; width: 40px'>xxxxxxxxxx</td></tr>\
             <tr><td id=a style='padding: 0; width: 40px'>x</td>\
             <td id=b style='padding: 0; width: 40px'>x</td></tr>",
        ),
        &[("t", 8.0, 100.0), ("a", 8.0, 50.0), ("b", 58.0, 50.0)],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn columns_that_all_state_a_height_share_a_spanning_cell_in_proportion() {
    let mut mismatches = Vec::new();
    // What is missing goes to the stated heights in proportion to them.
    mismatches.extend(check_spanning(
        "two even columns",
        &[
            &[("c", 2, Some(100))],
            &[("a", 1, Some(20)), ("b", 1, Some(20))],
        ],
        &[("t", 0.0, 100.0), ("a", 0.0, 50.0), ("b", 50.0, 50.0)],
    ));
    mismatches.extend(check_spanning(
        "two columns, one twice as high",
        &[
            &[("c", 2, Some(100))],
            &[("a", 1, Some(40)), ("b", 1, Some(20))],
        ],
        &[
            ("t", 0.0, 100.0),
            ("a", 0.0, 66.65625),
            ("b", 66.65625, 33.34375),
        ],
    ));
    // Two spanning cells side by side take a part of the table each.
    mismatches.extend(check_spanning(
        "spanning cells side by side",
        &[
            &[("c", 2, Some(60)), ("d", 2, Some(60))],
            &[
                ("a", 1, Some(10)),
                ("b", 1, Some(10)),
                ("e", 1, Some(10)),
                ("f", 1, Some(10)),
            ],
        ],
        &[
            ("t", 0.0, 120.0),
            ("c", 0.0, 60.0),
            ("d", 60.0, 60.0),
            ("a", 0.0, 30.0),
            ("b", 30.0, 30.0),
            ("e", 60.0, 30.0),
            ("f", 90.0, 30.0),
        ],
    ));
    // A spanning cell above and one below share the first two columns, and the
    // third column keeps the height of its cell.
    mismatches.extend(check_spanning(
        "a spanning cell above and one below",
        &[
            &[("d", 2, Some(100))],
            &[("g", 1, Some(30)), ("e", 1, Some(30)), ("f", 1, Some(30))],
            &[("c", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 130.0),
            ("d", 0.0, 100.0),
            ("g", 0.0, 50.0),
            ("e", 50.0, 50.0),
            ("f", 100.0, 30.0),
            ("c", 0.0, 100.0),
        ],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_column_no_cell_starts_in_takes_part_in_the_sharing_only_when_it_stands_alone() {
    let mut mismatches = Vec::new();
    // A column that no cell starts in and no spanning cell begins or ends at
    // joins its neighbour, and takes no share of its own: the cell above is
    // given the whole height of the one column that has a cell.
    mismatches.extend(check_spanning(
        "an empty column after",
        &[&[("c", 2, Some(100))], &[("a", 1, Some(30))]],
        &[("t", 0.0, 100.0), ("c", 0.0, 100.0), ("a", 0.0, 100.0)],
    ));
    mismatches.extend(check_spanning(
        "an empty column before",
        &[&[("e", 1, Some(30))], &[("c", 2, Some(100))]],
        &[("t", 0.0, 100.0), ("e", 0.0, 100.0), ("c", 0.0, 100.0)],
    ));
    mismatches.extend(check_spanning(
        "two empty columns after",
        &[&[("c", 3, Some(100))], &[("a", 1, Some(30))]],
        &[("t", 0.0, 100.0), ("c", 0.0, 100.0), ("a", 0.0, 100.0)],
    ));
    mismatches.extend(check_spanning(
        "an empty column after two",
        &[
            &[("c", 3, Some(100))],
            &[("a", 1, Some(30)), ("b", 1, Some(30))],
        ],
        &[("t", 0.0, 100.0), ("a", 0.0, 50.0), ("b", 50.0, 50.0)],
    ));
    // The same column is a column of its own when a spanning cell ends at it:
    // the cell of the column beside it keeps its height.
    mismatches.extend(check_spanning(
        "an empty column that a spanning cell ends at",
        &[
            &[("c", 2, Some(100)), ("e", 1, Some(30))],
            &[("g", 1, Some(30))],
        ],
        &[
            ("t", 0.0, 130.0),
            ("c", 0.0, 100.0),
            ("e", 100.0, 30.0),
            ("g", 0.0, 100.0),
        ],
    ));
    // Cut on both sides by the spanning cells, it is the one column that
    // states no height, and takes what the cells above and below lack.
    mismatches.extend(check_spanning(
        "an empty column between two spanning cells",
        &[
            &[("c", 2, Some(100)), ("e", 1, Some(20))],
            &[("g", 1, Some(20)), ("d", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 120.0),
            ("c", 0.0, 100.0),
            ("e", 100.0, 20.0),
            ("g", 0.0, 20.0),
            ("d", 20.0, 100.0),
        ],
    ));
    // A spanning cell that overlaps just one cell: the empty column is the
    // only one of the two to take what is missing.
    mismatches.extend(check_spanning(
        "a spanning cell over one cell and an empty column",
        &[
            &[("c", 2, Some(100))],
            &[("g", 1, Some(30)), ("d", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 130.0),
            ("c", 0.0, 130.0),
            ("g", 0.0, 30.0),
            ("d", 30.0, 100.0),
        ],
    ));
    mismatches.extend(check_spanning(
        "two spanning cells over the same columns",
        &[
            &[("c", 2, Some(100))],
            &[("d", 2, Some(100))],
            &[("g", 1, Some(30))],
        ],
        &[
            ("t", 0.0, 100.0),
            ("c", 0.0, 100.0),
            ("d", 0.0, 100.0),
            ("g", 0.0, 100.0),
        ],
    ));
    // A column of a cell that states no height beside the empty one: it is
    // stretched, and the empty column does not take a part.
    mismatches.extend(check_spanning(
        "a cell of no height stated beside an empty column",
        &[
            &[("c", 2, Some(100)), ("e", 1, None)],
            &[("g", 1, Some(30))],
        ],
        &[
            ("t", 0.0, 110.0),
            ("c", 0.0, 100.0),
            ("e", 100.0, 10.0),
            ("g", 0.0, 100.0),
        ],
    ));
    // With a second spanning cell that ends at the empty column, the column
    // of the cell that states no height takes part of what is missing in
    // proportion to its height.
    mismatches.extend(check_spanning(
        "a cell of no height stated and two spanning cells",
        &[
            &[("c", 2, Some(100)), ("e", 1, None)],
            &[("g", 1, Some(30)), ("d", 2, Some(100))],
        ],
        &[
            ("t", 0.0, 130.0),
            ("c", 0.0, 117.5),
            ("e", 117.5, 12.5),
            ("g", 0.0, 30.0),
            ("d", 30.0, 100.0),
        ],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// A `<td>` of 20px by 30px without padding.
fn cell(id: &str, attrs: &str) -> String {
    td(id, attrs, [20, 30], "0", "")
}

#[test]
fn a_collapsed_column_takes_no_height_and_no_spacing() {
    let cells = format!(
        "<tr>{}{}{}</tr>",
        cell("a", ""),
        cell("b", ""),
        cell("c", "")
    );
    let columns = "<col><col style='visibility: collapse'><col>";
    let mut mismatches = check(
        "vertical-rl",
        &table_element("vertical-rl", "0", &format!("{columns}{cells}")),
        &[
            ("t", [8.0, 8.0, 20.0, 60.0]),
            ("a", [8.0, 8.0, 20.0, 30.0]),
            ("b", [8.0, 38.0, 20.0, 0.0]),
            ("c", [8.0, 38.0, 20.0, 30.0]),
        ],
    );
    mismatches.extend(check(
        "vertical-lr",
        &table_element("vertical-lr", "3px", &format!("{columns}{cells}")),
        &[
            ("t", [8.0, 8.0, 26.0, 69.0]),
            ("a", [11.0, 11.0, 20.0, 30.0]),
            ("b", [11.0, 41.0, 20.0, 0.0]),
            ("c", [11.0, 44.0, 20.0, 30.0]),
        ],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_cell_spanning_a_collapsed_column_group_keeps_the_columns_that_show() {
    let rows = format!(
        "<colgroup style='visibility: collapse'><col></colgroup>\
         <tr>{}{}</tr><tr>{}{}{}</tr>",
        cell("a", "colspan=2"),
        cell("b", ""),
        cell("c", ""),
        cell("d", ""),
        cell("e", ""),
    );
    let mismatches = check(
        "vertical-rl",
        &table_element("vertical-rl", "4px", &rows),
        &[
            ("t", [8.0, 8.0, 52.0, 72.0]),
            ("a", [36.0, 12.0, 20.0, 30.0]),
            ("b", [36.0, 46.0, 20.0, 30.0]),
            ("c", [12.0, 12.0, 20.0, 0.0]),
            ("d", [12.0, 12.0, 20.0, 30.0]),
            ("e", [12.0, 46.0, 20.0, 30.0]),
        ],
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_collapsed_column_gives_up_its_share_of_the_height_the_table_states() {
    let cells = format!(
        "<tr>{}{}{}</tr>",
        cell("a", ""),
        cell("b", ""),
        cell("c", "")
    );
    let columns = "<col><col style='visibility: collapse'><col>";
    let table = |size: &str| {
        format!(
            "<table id=t style='writing-mode: vertical-rl; border-spacing: 0; {size}'>\
             {columns}{cells}</table>"
        )
    };
    let mut mismatches = Vec::new();
    for size in ["height: 150px", "min-height: 150px"] {
        mismatches.extend(check(
            size,
            &table(size),
            &[
                ("t", [8.0, 8.0, 20.0, 100.0]),
                ("a", [8.0, 8.0, 20.0, 50.0]),
                ("c", [8.0, 58.0, 20.0, 50.0]),
            ],
        ));
    }
    // A height below what the columns ask shrinks all three before the
    // collapsed one leaves: 40px shared by three is 13.33px each.
    mismatches.extend(check_extent(
        "height: 40px",
        &table("height: 40px"),
        &[("t", 8.0, 26.67), ("a", 8.0, 13.33), ("c", 21.33, 13.33)],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_table_whose_columns_all_collapse_keeps_the_spacing_around_them() {
    let rows = format!(
        "<col span=2 style='visibility: collapse'><tr>{}{}</tr>",
        cell("a", ""),
        cell("b", "")
    );
    let mismatches = check(
        "vertical-rl",
        &table_element("vertical-rl", "4px", &rows),
        &[("t", [8.0, 8.0, 28.0, 8.0]), ("a", [12.0, 12.0, 20.0, 0.0])],
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_collapsed_column_keeps_the_width_it_gives_its_row() {
    let rows = format!(
        "<col style='visibility: collapse'><col><tr>{}{}</tr><tr>{}{}</tr>",
        td("a", "", [50, 30], "0", ""),
        cell("b", ""),
        cell("c", ""),
        cell("d", ""),
    );
    let mismatches = check(
        "vertical-rl",
        &table_element("vertical-rl", "0", &rows),
        &[
            ("t", [8.0, 8.0, 70.0, 30.0]),
            ("b", [28.0, 8.0, 50.0, 30.0]),
            ("d", [8.0, 8.0, 20.0, 30.0]),
        ],
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// The vertical-rl table `t` of three 20px by 30px cells whose middle column
/// collapses, with the style `style`.
fn collapsed_middle_column(style: &str) -> String {
    format!(
        "<table id=t style='writing-mode: vertical-rl; border-spacing: 0; {style}'>\
         <col><col style='visibility: collapse'><col><tr>{}{}{}</tr></table>",
        cell("a", ""),
        cell("b", ""),
        cell("c", "")
    )
}

#[test]
fn a_collapsed_column_gives_up_its_share_of_the_height_a_flex_line_or_a_maximum_gives() {
    let mut mismatches = check(
        "flex",
        &format!(
            "<div style='display: flex'>{}</div>",
            collapsed_middle_column("")
        ),
        &[
            ("t", [8.0, 8.0, 20.0, 40.0]),
            ("a", [8.0, 8.0, 20.0, 20.0]),
            ("c", [8.0, 28.0, 20.0, 20.0]),
        ],
    );
    mismatches.extend(check(
        "max-height",
        &collapsed_middle_column("max-height: 60px"),
        &[
            ("t", [8.0, 8.0, 20.0, 40.0]),
            ("a", [8.0, 8.0, 20.0, 20.0]),
            ("c", [8.0, 28.0, 20.0, 20.0]),
        ],
    ));
    // A grid area keeps the columns that show at their height.
    mismatches.extend(check_extent(
        "grid",
        &format!(
            "<div style='display: grid'>{}</div>",
            collapsed_middle_column("")
        ),
        &[("t", 8.0, 60.0), ("a", 8.0, 30.0), ("c", 38.0, 30.0)],
    ));
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_collapsed_column_gives_up_its_share_of_the_caption_minimum() {
    let table = collapsed_middle_column("").replacen(
        "<col>",
        "<caption id=k style='padding: 0'><div style='height: 100px; width: 10px'></div>\
         </caption><col>",
        1,
    );
    let mismatches = check_extent(
        "caption",
        &table,
        &[("t", 8.0, 100.0), ("a", 8.0, 33.33), ("c", 41.33, 33.33)],
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// The expected boxes of a case, by id.
type Expected = &'static [(&'static str, [f32; 4])];

#[test]
fn cells_wrap_to_the_height_their_columns_give_them() {
    // Each case is the markup with `{m}` for the writing mode and the boxes
    // in `vertical-rl` and in `vertical-lr`.
    let cases: &[(&str, &str, Expected, Expected)] = &[
        (
            // A horizontal cell keeps its intrinsic width limits: its width
            // is its inline size, which the height of its column leaves as
            // it was.
            "a horizontal cell with a maximum width",
            "<table id=t style='writing-mode:{m};border-spacing:0'><tr><td id=a>X</td>\
             <td id=b style='writing-mode:horizontal-tb;max-width:min-content'>XX XX XX</td>\
             </tr></table>",
            &[
                ("t", [8.0, 8.0, 22.0, 44.0]),
                ("a", [8.0, 8.0, 22.0, 12.0]),
                ("b", [8.0, 20.0, 22.0, 32.0]),
            ],
            &[
                ("t", [8.0, 8.0, 22.0, 44.0]),
                ("a", [8.0, 8.0, 22.0, 12.0]),
                ("b", [8.0, 20.0, 22.0, 32.0]),
            ],
        ),
        (
            // The table's height leaves each column the longest word of its
            // cell, and the rows widen to the lines the text wraps into.
            "a table height",
            "<table id=t style='writing-mode:{m};border-spacing:0;height:60px'><tr>\
             <td id=a>XXXX XXXX XX</td><td id=b>XXXX XXXX XX</td>\
             <td id=c>XX XXX XXXX X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 42.0, 126.0]),
                ("a", [8.0, 8.0, 42.0, 42.0]),
                ("b", [8.0, 50.0, 42.0, 42.0]),
                ("c", [8.0, 92.0, 42.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 42.0, 126.0]),
                ("a", [8.0, 8.0, 42.0, 42.0]),
                ("b", [8.0, 50.0, 42.0, 42.0]),
                ("c", [8.0, 92.0, 42.0, 42.0]),
            ],
        ),
        (
            // A cell's height is the inline size it asks of its column, which
            // its longest word still floors.
            "a cell height",
            "<table id=t style='writing-mode:{m};border-spacing:2px'><tr>\
             <td id=a style='height:20px'>XX XXX XXXX X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 46.0, 46.0]),
                ("a", [10.0, 10.0, 42.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 46.0, 46.0]),
                ("a", [10.0, 10.0, 42.0, 42.0]),
            ],
        ),
        (
            // So is the height of a `<col>`.
            "a col height",
            "<table id=t style='writing-mode:{m};border-spacing:2px'>\
             <col style='height:20px'><col style='height:40px'><tr>\
             <td id=a>X</td><td id=b>XXXX XXXX XX</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 36.0, 68.0]),
                ("a", [10.0, 10.0, 32.0, 20.0]),
                ("b", [10.0, 32.0, 32.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 36.0, 68.0]),
                ("a", [10.0, 10.0, 32.0, 20.0]),
                ("b", [10.0, 32.0, 32.0, 42.0]),
            ],
        ),
        (
            // A column a cell sets the height of leaves out what the other
            // cells would like, and the row of the cell with a width of its
            // own still widens to the lines of its text.
            "a set column",
            "<table id=t style='writing-mode:{m};border-spacing:5px'>\
             <tr><td id=a>X X X</td></tr>\
             <tr><td id=b style='width:20px;height:40px'>XXXX XXXX XX</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 69.0, 52.0]),
                ("a", [50.0, 13.0, 22.0, 42.0]),
                ("b", [13.0, 13.0, 32.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 69.0, 52.0]),
                ("a", [13.0, 13.0, 22.0, 42.0]),
                ("b", [40.0, 13.0, 32.0, 42.0]),
            ],
        ),
        (
            // It is still as high as the longest word of any of its cells.
            "the minimum of a set column",
            "<table id=t style='writing-mode:{m};border-spacing:0'>\
             <tr><td id=a>XX XXX XXXX X</td></tr>\
             <tr><td id=b style='height:20px'>X X X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 64.0, 42.0]),
                ("a", [30.0, 8.0, 42.0, 42.0]),
                ("b", [8.0, 8.0, 22.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 64.0, 42.0]),
                ("a", [8.0, 8.0, 42.0, 42.0]),
                ("b", [50.0, 8.0, 22.0, 42.0]),
            ],
        ),
        (
            // The columns whose height nothing sets take what the table's
            // height adds.
            "a col height in a high table",
            "<table id=t style='writing-mode:{m};height:200px;border-spacing:0'>\
             <col style='height:20px'><col><tr><td id=a>X</td><td id=b>X</td></tr></table>",
            &[
                ("a", [8.0, 8.0, 12.0, 20.0]),
                ("b", [8.0, 28.0, 12.0, 180.0]),
            ],
            &[
                ("a", [8.0, 8.0, 12.0, 20.0]),
                ("b", [8.0, 28.0, 12.0, 180.0]),
            ],
        ),
        (
            "a cell height in a high table",
            "<table id=t style='writing-mode:{m};height:200px;border-spacing:0'><tr>\
             <td id=a style='height:20px'>X</td><td id=b>X</td></tr></table>",
            &[
                ("a", [8.0, 8.0, 12.0, 22.0]),
                ("b", [8.0, 30.0, 12.0, 178.0]),
            ],
            &[
                ("a", [8.0, 8.0, 12.0, 22.0]),
                ("b", [8.0, 30.0, 12.0, 178.0]),
            ],
        ),
        (
            // When every column is set, they share it in proportion.
            "set columns in a high table",
            "<table id=t style='writing-mode:{m};height:200px;border-spacing:0'><tr>\
             <td id=a style='height:20px'>X</td><td id=b style='height:40px'>X</td></tr></table>",
            &[
                ("a", [8.0, 8.0, 12.0, 68.75]),
                ("b", [8.0, 76.75, 12.0, 131.25]),
            ],
            &[
                ("a", [8.0, 8.0, 12.0, 68.75]),
                ("b", [8.0, 76.75, 12.0, 131.25]),
            ],
        ),
        (
            // A collapsed column leaves the others to wrap all the same.
            "a collapsed column",
            "<table id=t style='writing-mode:{m};border-spacing:0;height:60px'>\
             <col><col><col><col style='visibility:collapse'><tr>\
             <td id=a>XXXX XXXX XX</td><td id=b>XXXX XXXX XX</td>\
             <td id=c>XXXX XXXX XX</td><td>X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 32.0, 126.0]),
                ("a", [8.0, 8.0, 32.0, 42.0]),
                ("b", [8.0, 50.0, 32.0, 42.0]),
                ("c", [8.0, 92.0, 32.0, 42.0]),
            ],
            &[
                ("t", [8.0, 8.0, 32.0, 126.0]),
                ("a", [8.0, 8.0, 32.0, 42.0]),
                ("b", [8.0, 50.0, 32.0, 42.0]),
                ("c", [8.0, 92.0, 32.0, 42.0]),
            ],
        ),
        (
            // The cells of a collapsed column keep the height it had for the
            // rows: their text does not wrap as if it had none.
            "the cells of a collapsed column",
            "<table id=t style='writing-mode:{m};border-spacing:0'>\
             <col><col style='visibility:collapse'><tr>\
             <td id=a>X</td><td id=b>X X X X X</td></tr></table>",
            &[("t", [8.0, 8.0, 12.0, 12.0]), ("a", [8.0, 8.0, 12.0, 12.0])],
            &[("t", [8.0, 8.0, 12.0, 12.0]), ("a", [8.0, 8.0, 12.0, 12.0])],
        ),
        (
            "the cells of a collapsed column in a set table height",
            "<table id=t style='writing-mode:{m};border-spacing:0;height:40px'>\
             <col><col style='visibility:collapse'><tr>\
             <td id=a>XX XX</td><td id=b>X X X X X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 52.0, 23.63]),
                ("a", [8.0, 8.0, 52.0, 23.63]),
            ],
            &[
                ("t", [8.0, 8.0, 52.0, 23.63]),
                ("a", [8.0, 8.0, 52.0, 23.63]),
            ],
        ),
        (
            // A cell spanning columns that are all set wraps to their height.
            "a span over set columns",
            "<table id=t style='writing-mode:{m};border-spacing:5px'>\
             <col style='height:40px'><col style='height:40px'><tr>\
             <td id=a colspan=2>XX XXX XXXX X</td></tr></table>",
            &[
                ("t", [8.0, 8.0, 32.0, 95.0]),
                ("a", [13.0, 13.0, 22.0, 85.0]),
            ],
            &[
                ("t", [8.0, 8.0, 32.0, 95.0]),
                ("a", [13.0, 13.0, 22.0, 85.0]),
            ],
        ),
    ];
    let mut mismatches = Vec::new();
    for &(label, markup, rl, lr) in cases {
        for (mode, expected) in [("vertical-rl", rl), ("vertical-lr", lr)] {
            mismatches.extend(check(
                &format!("{label}, {mode}"),
                &markup.replace("{m}", mode),
                expected,
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
