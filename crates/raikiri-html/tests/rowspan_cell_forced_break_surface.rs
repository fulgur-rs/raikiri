//! A break forced before a box inside a table cell that spans rows ends the
//! cell's fragment there but not the rows: what follows it in the cell goes
//! on at the top of the next page, overflowing the cell, while the rows the
//! cell spans and the flow after the table keep their places. The cells
//! beside it in the row the break falls in align within the part of that row
//! above the break when the rows end on that page. A break forced after a
//! box breaks the rows after the cell's first row instead, unless what the
//! cell holds overflows it already; a break in a cell of one row and a break
//! before the first box of the cell still break the rows. A box that forces
//! a break before and after itself makes what follows overflow the cell, as
//! its break before alone does, and a table that repeats a header or footer
//! breaks its rows the same way.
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

#[test]
fn a_break_forced_before_a_box_in_a_cell_spanning_rows_leaves_the_rows_in_place() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr><tr><td style="padding:0">W</td></tr></table><div>Z</div>"#,
            &["G@0,0 W@20,60 X@20,0 Y@20,30", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr><tr><td style="padding:0">V</td><td style="padding:0">W</td></tr></table><div>Z</div>"#,
            &["G@0,0 V@0,60 W@20,60 X@20,0 Y@20,30", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0">X</td><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@20,0 X@0,0 Y@0,30 Z@0,60", "H@20,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0">A</td><td style="padding:0">B</td></tr><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["A@0,0 B@20,0 G@0,30 X@20,30 Y@20,60", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div>G</div><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div>G</div><div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 I@0,30 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 I@0,30 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div><div style="break-before:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<br>G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 G@0,30 X@20,8 Y@20,53", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page;margin-top:10px">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,38 Z@0,70", "H@0,10"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div style="height:200px">Z</div><div>Q</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0", "Q@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div><div style="break-before:page">I</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 Z@0,0", "I@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H<br>H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 H@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div><div style="break-before:page"><div>H</div></div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<span style="break-after:page">g</span><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@40,0 Y@40,30 Z@0,60 g@20,0", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="position:absolute;break-after:page"></div><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><span style="break-after:page">G</span><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><span><span style="display:inline-block;break-after:page">G</span></span><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
    ]);
}

#[test]
fn cells_beside_the_break_align_within_the_rows_above_it() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 I@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr><tr><td style="padding:0">V</td><td style="padding:0">W</td></tr></table>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 I@0,30 V@0,0 W@20,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0">A</td><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">B</td><td style="padding:0">Y</td></tr></table>"#,
            &["A@0,0 B@0,53 G@20,0 X@40,0 Y@40,53", "H@20,0 I@20,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H<br>H<br>H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table>"#,
            &["G@0,0 X@20,15 Y@20,60", "H@0,0 H@0,30 H@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H<br>H<br>H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,15 Y@20,60", "H@0,0 H@0,30 H@0,60 Z@0,20"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page;height:200px">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 Y@20,15", "Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td rowspan=2 style="padding:0">X</td><td style="padding:0">A</td></tr><tr><td style="padding:0">B</td></tr></table>"#,
            &["A@40,8 B@40,53 G@0,0 X@20,30", "H@0,0 I@0,30"],
        ),
    ]);
}

#[test]
fn breaks_after_boxes_and_in_cells_of_one_row_still_break_the_rows() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>H</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div>H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td><td style="padding:0">W</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,35", "H@0,0 W@20,30 Y@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div style="break-after:page">G</div>H</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td><td style="padding:0">W</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,35", "H@0,0 W@20,30 Y@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["H@0,15 X@20,0 Y@20,30 Z@0,60"],
        ),
        (
            r#"<div style="height:50px"></div><table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,50 X@20,50", "H@0,0 Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-after:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 X@20,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<div>F</div><table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top;height:50px">MR<br>V<div style="break-before:page">O</div></td><td style="padding:0;height:60px">B</td></tr><tr><td style="padding:0">B</td></tr><tr><td style="padding:0">X</td></tr></table><div>Z</div>"#,
            &[
                "B@40,45 F@0,0 M@0,30 R@20,30 V@0,60",
                "B@40,0 O@0,0 X@40,30 Z@0,60",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:bottom"><div><div style="break-after:page">S</div></div><div style="break-before:page">V</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">A</td></tr></table><div>Z</div>"#,
            &["S@0,0 X@20,0", "A@20,0 V@0,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="display:contents"><div style="break-after:page">G</div></div><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 Y@20,0 Z@0,30"],
        ),
    ]);
}

#[test]
fn a_break_forced_after_a_block_inside_an_inline_box_still_breaks_the_rows() {
    // Chromium ends the first page after the first row here, as it does for
    // any break forced after a box before the moved one. Only that first page
    // is checked: the later pages follow the general handling of a break
    // forced after a box in such a cell.
    for body in [
        r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><span><div style="break-after:page">G</div></span><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
        r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><span><span><div style="break-after:page">G</div></span></span><div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
    ] {
        assert_eq!(pages(body)[0], "G@0,0 X@20,0", "{body}");
    }
}

#[test]
fn a_break_forced_after_a_box_in_a_cell_spanning_rows_breaks_the_rows_after_its_first() {
    // The first row stays whole on the page the break leaves, wherever in
    // the cell the break falls, and the rows after it start the next page
    // with their heights, while what follows the break in the cell starts
    // that page too.
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>H<div>I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 I@0,30 Y@20,0 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>H<div>I</div><div>J</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 I@0,30 J@0,60 Y@20,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>H<div>I</div></td><td style="padding:0;vertical-align:top">X<br>X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 X@20,30", "H@0,0 I@0,30 Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-after:page">H</div>I</td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 X@20,0", "I@0,0 Y@20,0 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div>H</div><div>I</div><div>J</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0",
                "B@20,0 C@20,40 H@0,0 I@0,30 J@0,60",
                "Z@0,0",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div><div>J</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 H@0,30 I@0,60",
                "B@20,0 C@20,40 J@0,0",
                "Z@0,0",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div>H</div></td><td style="padding:0;vertical-align:top">A<br>A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 A@20,30 G@0,0", "B@20,0 C@20,30 H@0,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div><div>J</div></td><td style="padding:0;vertical-align:top">A<br>A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 A@20,30 G@0,0 H@0,30 I@0,60",
                "B@20,0 C@20,30 J@0,0 Z@0,60",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div><div>J</div><div>K</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 H@0,30 I@0,60",
                "B@20,0 C@20,50 J@0,0 K@0,30",
                "Z@0,0",
            ],
        ),
    ]);
}

#[test]
fn a_break_forced_in_content_that_overflows_a_cell_spanning_rows_leaves_the_rows() {
    assert_pages(&[(
        r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page"><div style="break-after:page">H</div></div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
        &["G@0,0 X@20,0 Y@20,53", "H@0,0 Z@0,0", "I@0,0"],
    )]);
}

#[test]
fn a_break_forced_before_a_box_away_from_an_earlier_break_after_overflows_the_cell() {
    // The break forced after the first box breaks the rows; the one forced
    // before a later box, with content between them, leaves the rows where
    // that first break put them.
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div style="break-after:page">H</div><div>I</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "H@0,0", "B@20,0 C@20,30 I@0,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div>H<div style="break-before:page">I</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "B@20,0 C@20,30 H@0,0 Z@0,60", "I@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div>H</div><div style="break-before:page">I</div><div>J</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "B@20,0 C@20,40 H@0,0", "I@0,0 J@0,30 Z@0,0"],
        ),
    ]);
}

#[test]
fn a_break_forced_after_a_box_and_before_the_next_breaks_the_rows_once() {
    // An empty box with `display: contents` between them leaves them one
    // break.
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div style="break-before:page">H</div><div>I</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "B@20,0 C@20,30 H@0,0 I@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div style="display:contents"></div><div style="break-before:page">H</div><div>I</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "B@20,0 C@20,30 H@0,0 I@0,30 Z@0,60"],
        ),
    ]);
}

#[test]
fn a_box_forcing_breaks_before_and_after_itself_in_a_cell_spanning_rows_overflows_the_cell() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page;break-after:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page;break-after:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,53", "H@0,0 Z@0,0", "I@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="break-before:page"><div style="break-after:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top">G<div style="break-before:page;break-after:page">H</div><div>I</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 B@20,30 C@20,60 G@0,0", "H@0,0 Z@0,0", "I@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div style="display:contents"><div style="break-before:page;break-after:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<div><div style="break-before:page;break-after:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,30 Z@0,60", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:middle"><div style="break-after:page">G</div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:middle">A</td></tr><tr><td style="padding:0;vertical-align:middle">B</td></tr><tr><td style="padding:0;vertical-align:middle">C</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "H@0,0", "B@20,0 C@20,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0", "H@0,0", "B@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:contents"><div style="break-before:page;break-after:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div><div style="break-after:page">G</div></div><div><div style="break-before:page;break-after:page">H</div></div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:contents"></div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="position:absolute;break-after:page"></div><div style="break-before:page;break-after:page">H</div><!-- c --></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><span>s</span><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "Y@20,0 Z@0,45 s@0,0", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>g<div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "Y@20,0 Z@0,45 g@0,0", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:contents"><div style="break-after:page">K</div></div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "K@0,0", "H@0,0", "Y@20,0 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:none"></div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="float:left;width:20px"></div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="break-before:page;break-after:page">H</div><div style="display:none"></div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="break-before:page;break-after:page">H</div><div style="float:left;width:20px"></div><div style="position:absolute"></div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:contents"><div style="break-before:page;break-after:page">H</div>h</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,45 h@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div><div style="break-before:page">H</div>h</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0 Y@20,0 Z@0,45 h@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div><div style="display:contents"> </div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "H@0,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">G<span><div style="break-before:page">H</div></span><div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,45", "H@0,0 I@0,30 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div>K</div><div></div><span style="display:inline-block">i</span><span><span style="display:inline-block">j</span></span><div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["I@0,60 K@0,0 X@40,0 i@0,30 j@20,30", "Y@40,0 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><span style="display:inline-block">i</span><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "Y@20,0 Z@0,45 i@0,0", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div></div><div style="break-before:page;break-after:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0", "Y@20,0 Z@0,30", "H@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div style="contain:size;height:60px"><div>K</div><div style="break-before:page">L</div></div><div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["I@0,60 K@0,0 L@0,30 X@20,0", "Y@20,0 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div style="contain:size;height:30px"><div style="break-before:page">L</div></div><div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["I@0,30 L@0,0 X@20,0", "Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top">G<div style="overflow:hidden;height:30px"><div style="break-before:page">L</div></div><div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,45", "I@0,30 L@0,0 Z@0,0"],
        ),
    ]);
}

#[test]
fn a_break_forced_in_a_cell_spanning_rows_of_a_table_with_a_repeated_header_or_footer() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><thead><tr><td colspan=2 style="padding:0">T</td></tr></thead><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,30 T@0,0 X@20,30 Y@20,60", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td colspan=2 style="padding:0">F</td></tr></tfoot><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["F@0,60 G@0,0 X@20,0 Y@20,30", "H@0,0 Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td colspan=2 style="padding:0">T</td></tr></thead><tr><td rowspan=2 style="padding:0"><div style="break-after:page">G</div>H</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,30 T@0,0 X@20,30", "H@0,0 Y@20,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0">T</td></tr></thead><tr><td style="padding:0">G<div style="break-before:page">H</div></td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,30 T@0,0", "H@0,0 Y@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td colspan=2 style="padding:0">T</td></tr></thead><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div></td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr><tr><td style="padding:0">W</td><td style="padding:0">V</td></tr></table><div>Z</div>"#,
            &["G@0,30 T@0,0 X@20,30 Y@20,60", "H@0,0 V@20,0 W@0,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td colspan=2 style="padding:0">F</td></tr></tfoot><tr><td rowspan=2 style="padding:0">G<div style="break-before:page">H</div>I</td><td style="padding:0">X</td></tr><tr><td style="padding:0">Y</td></tr></table><div>Z</div>"#,
            &["G@0,0 X@20,0 Y@20,53", "F@0,0 H@0,0 I@0,30 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td colspan=2 style="padding:0">T</td></tr></thead><tr><td rowspan=3 style="padding:0;vertical-align:top"><div style="break-after:page">G</div><div>H</div></td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &["A@20,30 G@0,30 T@0,0", "B@20,0 C@20,30 H@0,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td colspan=2 style="padding:0">T</td></tr></thead><tr><td rowspan=2 style="padding:0;vertical-align:top">G<div style="break-before:page">H</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr><tr><td style="padding:0;vertical-align:top">A</td><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td><td style="padding:0;vertical-align:top">D</td></tr><tr><td style="padding:0;vertical-align:top">E</td><td style="padding:0;vertical-align:top">F</td></tr></table><div>Z</div>"#,
            &[
                "G@0,30 T@0,0 X@20,30 Y@20,60",
                "A@0,0 B@20,0 C@0,30 D@20,30 E@0,60 F@20,60 H@0,0",
                "Z@0,0",
            ],
        ),
    ]);
}

#[test]
fn a_break_forced_after_a_box_breaks_the_rows_of_a_table_crossing_the_page_end() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div>J</td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 H@0,30 I@0,60",
                "B@20,0 C@20,40 J@0,0",
                "Z@0,0",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=4 style="padding:0;vertical-align:top"><div>G</div><div style="break-after:page">H</div>J</td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C</td></tr><tr><td style="padding:0;vertical-align:top">D</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 H@0,30",
                "B@20,0 C@20,30 D@20,60 J@0,0",
                "Z@0,0",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div>J</td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr></table><div>Z</div>"#,
            &["A@20,0 G@0,0 H@0,30 I@0,60", "B@20,0 J@0,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div style="break-after:page">I</div>J</td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C<br>C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 I@0,30",
                "B@20,0 C@20,30 C@20,60 J@0,0",
                "Z@0,0",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td rowspan=3 style="padding:0;vertical-align:top"><div>G</div><div>H</div><div style="break-after:page">I</div>J</td><td style="padding:0;vertical-align:top">A</td></tr><tr><td style="padding:0;vertical-align:top">B</td></tr><tr><td style="padding:0;vertical-align:top">C<br>C<br>C</td></tr></table><div>Z</div>"#,
            &[
                "A@20,0 G@0,0 H@0,30 I@0,60",
                "B@20,0 C@20,30 C@20,60 J@0,0",
                "C@20,0 Z@0,30",
            ],
        ),
    ]);
}

#[test]
fn a_break_forced_at_the_end_of_a_cell_after_deeply_nested_boxes_breaks_the_rows() {
    let nested = format!("{}K{}", "<div>".repeat(130), "</div>".repeat(130));
    assert_pages(&[(
        &format!(
            r#"<table style="border-spacing:0"><tr><td rowspan=2 style="padding:0">{nested}<div style="break-after:page">I</div></td><td style="padding:0;vertical-align:top">X</td></tr><tr><td style="padding:0;vertical-align:top">Y</td></tr></table><div>Z</div>"#
        ),
        &["I@0,30 K@0,0 X@20,0", "Y@20,0 Z@0,30"],
    )]);
}
