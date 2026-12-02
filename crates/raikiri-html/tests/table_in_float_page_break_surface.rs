//! A table inside a float, or a float that is a table, breaks across pages
//! as a table in the page flow does: a break forced in a cell, before a row
//! or in a caption starts the next page, a row that crosses the page end
//! moves to it, and the lines of a cell that cross the page end start it.
//! The float grows with what moved inside it, the flow beside it stays, and
//! the boxes that clear it follow its new end. A table that a paragraph lays
//! out among its lines breaks between the lines of its cells the same way.
//!
//! The positions are the ones Chromium prints for the same documents
//! (`page.pdf` with 100px square pages). Each 20px Ahem glyph is shown as
//! `text@x,top` on its page, sorted, with 30px lines.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn pages(body: &str) -> Vec<String> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:100px 100px;margin:0}}\
         body{{margin:0;font:20px/30px Ahem}}</style>{body}"
    );
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    result
        .pages()
        .map(|page| {
            let mut glyphs = Vec::new();
            for run in page.text_runs() {
                // The 20px Ahem baseline sits 21px below the top of its 30px line.
                let top = (run.origin.1 - 21.0).round() as i32;
                let mut x = run.origin.0.round() as i32;
                for glyph in run.text.chars() {
                    if glyph != ' ' {
                        glyphs.push(format!("{glyph}@{x},{top}"));
                    }
                    x += 20;
                }
            }
            glyphs.sort();
            glyphs.join(" ")
        })
        .collect()
}

fn assert_pages(cases: &[(&str, &[&str])]) {
    for (body, expected) in cases {
        assert_eq!(&pages(body), expected, "{body}");
    }
}

const FLOAT: &str = r#"<div style="float:left;width:40px">"#;
const RIGHT_FLOAT: &str = r#"<div style="float:right;width:40px">"#;
const TABLE_FLOAT: &str = r#"<div style="float:left;width:40px;display:table">"#;
const CLEAR: &str = r#"<div style="clear:both">C</div>"#;
const TIGHT_TABLE: &str = r#"<table style="border-spacing:0">"#;
const TIGHT_CELL: &str = r#"<td style="padding:0">"#;

#[test]
fn a_break_forced_in_a_cell_of_a_table_in_a_float_starts_the_next_page() {
    let table =
        r#"F<table><tr><td>G<div style="break-before:page">H</div></td></tr></table></div>"#;
    assert_pages(&[
        (
            &format!("{FLOAT}{table}Z"),
            &["F@0,0 G@3,33 Z@40,0", "H@3,0"],
        ),
        (
            &format!("{RIGHT_FLOAT}{table}Z"),
            &["F@60,0 G@63,33 Z@0,0", "H@63,0"],
        ),
        (
            &format!("{FLOAT}{table}{CLEAR}"),
            &["F@0,0 G@3,33", "C@0,33 H@3,0"],
        ),
        (
            &format!(r#"{TABLE_FLOAT}F<div style="break-before:page">H</div></div>Z"#),
            &["F@0,0 Z@40,0", "H@0,0"],
        ),
    ]);
}

#[test]
fn a_break_forced_before_a_row_of_a_table_in_a_float_starts_the_next_page() {
    assert_pages(&[
        (
            &format!(
                r#"{FLOAT}F<table><tr><td>G</td></tr><tr style="break-before:page"><td>H</td></tr></table></div>Z"#
            ),
            &["F@0,0 G@3,33 Z@40,0", "H@3,1"],
        ),
        (
            &format!(
                r#"{TABLE_FLOAT}<div style="display:table-row"><div style="display:table-cell">G</div></div><div style="display:table-row;break-before:page"><div style="display:table-cell">H</div></div></div>Z"#
            ),
            &["G@0,0 Z@40,0", "H@0,0"],
        ),
    ]);
}

#[test]
fn a_break_forced_in_a_caption_of_a_table_in_a_float_starts_the_next_page() {
    assert_pages(&[(
        &format!(
            r#"{FLOAT}F<table><caption>C<div style="break-before:page">H</div></caption><tr><td>G</td></tr></table></div>Z"#
        ),
        &["C@3,30 F@0,0 Z@40,0", "G@3,33 H@3,0"],
    )]);
}

#[test]
fn a_cell_beside_one_a_forced_break_splits_in_a_float_is_aligned_in_its_fragment() {
    assert_pages(&[(
        &format!(
            r#"{FLOAT}F<table><tr><td>G</td><td>X<div style="break-before:page">H</div></td></tr></table></div>Z"#
        ),
        &["F@0,0 G@3,51 X@27,33 Z@40,0", "H@27,0"],
    )]);
}

#[test]
fn the_lines_of_a_cell_in_a_float_that_cross_the_page_end_start_the_next_page() {
    let lines = format!("{TIGHT_TABLE}<tr>{TIGHT_CELL}G<br>H<br>I<br>J</td></tr></table></div>");
    assert_pages(&[
        (
            &format!("{FLOAT}F{lines}Z"),
            &["F@0,0 G@0,30 H@0,60 Z@40,0", "I@0,0 J@0,30"],
        ),
        (
            &format!("{FLOAT}F{lines}{CLEAR}"),
            &["F@0,0 G@0,30 H@0,60", "C@0,60 I@0,0 J@0,30"],
        ),
        (
            &format!("{TABLE_FLOAT}G<br>H<br>I<br>J<br>K</div>Z"),
            &["G@0,0 H@0,30 I@0,60 Z@40,0", "J@0,0 K@0,30"],
        ),
        (
            &format!(r#"{TABLE_FLOAT}G<br>H<br>I<br>J<br>K</div><div style="clear:left">C</div>"#),
            &["G@0,0 H@0,30 I@0,60", "C@0,60 J@0,0 K@0,30"],
        ),
        // The cell that the page end splits is laid out from its top, and the
        // one beside it stays in the row's first fragment.
        (
            &format!(
                r#"{FLOAT}F{TIGHT_TABLE}<tr><td style="padding:0;vertical-align:middle">G<br>H<br>I<br>J</td>{TIGHT_CELL}X</td></tr></table></div>Z"#
            ),
            &["F@0,0 G@0,30 H@0,60 X@20,30 Z@40,0", "I@0,0 J@0,30"],
        ),
        (
            &format!(
                r#"{FLOAT}{TIGHT_TABLE}<tr><td style="padding:0;height:150px">G</td></tr></table></div>Z"#
            ),
            &["G@0,0 Z@40,0", ""],
        ),
    ]);
}

#[test]
fn a_row_of_a_table_in_a_float_that_crosses_the_page_end_moves_to_the_next_page() {
    let row = |text: &str| format!("<tr>{TIGHT_CELL}{text}</td></tr>");
    assert_pages(&[
        (
            &format!(
                "{FLOAT}{TIGHT_TABLE}{}{}{}{}</table></div>Z",
                row("G"),
                row("H"),
                row("I"),
                row("J")
            ),
            &["G@0,0 H@0,30 I@0,60 Z@40,0", "J@0,0"],
        ),
        (
            &format!(
                r#"{FLOAT}<div style="height:50px"></div>{TIGHT_TABLE}<tr>{TIGHT_CELL}G</td>{TIGHT_CELL}H<br>I</td></tr>{}</table></div>{CLEAR}"#,
                row("J")
            ),
            &["", "G@0,15 H@20,0 I@20,30 J@0,60", "C@0,0"],
        ),
        (
            &format!(
                r#"{FLOAT}<div style="height:50px"></div>{TIGHT_TABLE}<tr style="break-inside:avoid">{TIGHT_CELL}G<br>H</td></tr></table></div>{CLEAR}"#
            ),
            &["", "C@0,60 G@0,0 H@0,30"],
        ),
    ]);
}

#[test]
fn the_lines_of_a_cell_of_a_table_among_the_lines_of_a_paragraph_start_the_next_page() {
    let lines = format!("{TIGHT_TABLE}<tr>{TIGHT_CELL}G<br>H<br>I<br>J</td></tr></table>");
    assert_pages(&[
        (
            &format!(r#"<div style="width:40px">F{lines}</div>Z"#),
            &["F@0,0 G@0,30 H@0,60", "I@0,0 J@0,30 Z@0,60"],
        ),
        (
            &format!(r#"<div style="width:40px">F{lines}</div><div>Z</div>"#),
            &["F@0,0 G@0,30 H@0,60", "I@0,0 J@0,30 Z@0,60"],
        ),
        (
            &format!("<div>F</div>{lines}Z"),
            &["F@0,0 G@0,30 H@0,60", "I@0,0 J@0,30 Z@0,60"],
        ),
        // The widows of the cell's paragraph move with the line that crosses
        // the page end.
        (
            &format!(
                r#"<div style="height:9px"></div><table style="border-spacing:0;width:20px"><tr>{TIGHT_CELL}G H I J</td></tr></table>Z"#
            ),
            &["G@0,9 H@0,39", "I@0,0 J@0,30 Z@0,60"],
        ),
    ]);
}
