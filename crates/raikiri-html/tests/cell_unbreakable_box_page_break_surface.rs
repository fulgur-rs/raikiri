//! A box in a table cell that no page break goes through, as a box with
//! `contain: size` or a replaced image, moves down to the next page inside
//! its cell when it crosses the page end, as a box that avoids a break inside
//! it does: the row grows to hold it and the flow after it in the cell
//! follows. A paragraph whose last line and closing padding do not fit before
//! the page end moves down with its top padding and border too. On a page
//! that a row continues on, such a box goes below the copy of the table's
//! repeated header. On a page that closes with the copy of the table's
//! repeated footer, a line or such a box that runs into that copy moves down
//! to the next page as one that runs past the page end does. A paragraph of
//! one line of atomic inlines alone, and a row flex container with a piece
//! that no break goes through, move down inside their cell the same way.
//! So do a grid container whose first row holds such a box, and a box that
//! avoids a break inside it below the padding or border of a wrapper, which
//! moves down with those edges, unless an avoided break ties it to the box
//! before it. A float that holds such a box below its padding moves down too.
//! A line of atomic inlines alone laid out right after a block in the cell's
//! own paragraph moves down inside the cell when it crosses the page end, or
//! runs into the copy of the repeated footer, and goes below the copy of the
//! repeated header; after a block that forces a break after it, the line
//! starts the next page. A box with no content of its own that a page break cuts
//! where the copy of the repeated footer starts, or that goes on below the
//! copy of the repeated header, grows by the room of those copies, unless a
//! cell beside it runs past where the footer copy starts too.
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
fn boxes_that_no_break_goes_through_move_down_inside_their_cell() {
    assert_pages(&[
        (
            r#"<div>F</div><table><tr><td><div>G</div><div style="height:50px;width:20px;contain:size"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "I@3,50", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G</div><img style="display:block;width:20px;height:40px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "I@3,40", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div style="height:40px;width:20px;contain:size"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@0,30", "I@0,0 Z@0,30"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G</div><div style="height:150px;width:20px;contain:size"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "", "I@3,50", "Z@0,0"],
        ),
    ]);
}

#[test]
fn a_paragraph_whose_closing_edges_cross_the_page_end_moves_down_with_its_top_edges() {
    assert_pages(&[
        (
            r#"<div>F</div><table><tr><td><div>G</div><div style="padding:5px">H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "H@8,5 I@3,40", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div style="padding:5px">H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "H@8,5 I@3,40", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td><div>G</div><div style="padding:3px">H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,45", "H@6,15 I@3,48", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div style="padding:5px">J</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,50 J@5,15", "Z@0,0"],
        ),
    ]);
}

#[test]
fn boxes_moved_down_inside_a_cell_go_below_the_repeated_header_copy() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:50px;width:20px;contain:size"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,60", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>J</div><img style="display:block;width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 J@0,70", "I@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:50px;width:20px;break-inside:avoid"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,60", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td><div>G</div><img style="display:block;width:20px;height:40px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,45", "I@3,52", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>J</div><div style="padding-top:5px;border-top:2px solid"><img style="display:block;width:20px;height:30px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 J@0,70", "I@0,47", "Z@0,0"],
        ),
    ]);
}

#[test]
fn content_that_runs_into_the_repeated_footer_copy_moves_down_inside_its_cell() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div>J</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 J@0,60", "I@0,0 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="break-inside:avoid">J</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 J@0,60", "I@0,0 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="break-inside:avoid;height:40px;width:20px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,40", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><img style="display:block;width:20px;height:40px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,40", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="contain:size;height:35px;width:20px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35", "Z@0,0"],
        ),
        (
            r#"<div style="height:40px"></div><table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:20px"></td></tr></tfoot><tr><td style="padding:0"><div style="padding:5px">Y</div><div style="height:70px;width:20px;contain:size"></div><div>Y</div></td></tr></table><div>Z</div>"#,
            &["Y@5,45", "", "Y@0,0 Z@0,50"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="break-inside:avoid;height:35px;width:20px"></div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div style="height:30px"></div><div style="padding-top:5px"><img style="display:block;width:20px;height:30px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0", "I@0,35", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div style="height:30px"></div><div style="padding-top:5px"><div style="contain:size;height:30px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0", "I@0,35", "Z@0,0"],
        ),
    ]);
}

#[test]
fn atomic_inline_lines_and_flex_containers_move_down_inside_their_cell() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div><img style="width:20px;height:30px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:5px"></div><div><img style="width:20px;height:30px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="display:flex"><div style="break-inside:avoid;height:35px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="display:flex"><img style="width:20px;height:35px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div><img style="width:20px;height:30px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39 Z@0,69"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div style="display:flex"><div style="break-inside:avoid;height:35px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35 Z@0,65"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div style="display:flex"><img style="width:20px;height:35px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35 Z@0,65"],
        ),
    ]);
}

#[test]
fn grid_containers_and_boxes_below_a_wrapper_edge_move_down_inside_their_cell() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div style="display:grid;grid-template-columns:1fr 1fr"><img style="width:20px;height:35px"><div>J</div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35 J@20,0 Z@0,65"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="display:grid;grid-template-columns:1fr 1fr"><img style="width:20px;height:35px"><div>J</div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35 J@20,0", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div style="display:grid"><img style="width:20px;height:35px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35 Z@0,65"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><div style="display:grid;grid-template-columns:1fr 1fr"><img style="width:20px;height:20px"><div>J</div><img style="width:20px;height:30px"><div>K</div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 J@20,70", "I@0,30 K@20,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div style="height:45px"></div><div style="padding-top:5px"><div style="break-inside:avoid;height:30px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0", "I@0,35 Z@0,65"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div style="height:45px"></div><div style="padding-top:5px;border-top:2px solid"><div style="break-inside:avoid;height:28px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0", "I@0,35 Z@0,65"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div style="height:45px"></div><div style="margin-top:5px"><div style="break-inside:avoid;height:30px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0", "I@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div style="break-after:avoid">A</div><div style="height:35px"></div><div style="padding-top:5px"><div style="break-inside:avoid;height:30px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["A@0,0", "I@0,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>A</div><div style="height:35px;break-after:avoid"></div><div style="padding-top:5px"><div style="break-inside:avoid;height:30px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["A@0,0", "I@0,0 Z@0,30"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>A</div><div>B</div><div style="float:left;padding-top:5px"><div style="break-inside:avoid;height:40px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["A@0,0 B@0,30 I@0,60", "Z@0,45"],
        ),
    ]);
}

#[test]
fn an_atomic_inline_line_after_a_block_in_the_cell_moves_down_inside_it() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39 Z@0,69"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><img style="width:20px;height:30px"></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "Z@0,39"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G</div><div style="height:15px"></div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "I@3,39", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,49", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div><div>K</div><div style="height:10px"></div><img style="width:20px;height:30px"></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 I@0,60", "J@0,0 K@0,30", "Z@0,39"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div><div>K</div><img style="width:20px;height:30px"></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 K@0,40", "Z@0,49"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:3px"><div style="height:10px;width:20px"></div><div>K</div><div>G</div><div>Y</div><div>G</div><img style="width:20px;height:30px"></td></tr></table><div>Z</div>"#,
            &["G@3,43 K@3,13", "G@3,30 Y@3,0", "Z@0,2"],
        ),
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><img style="width:20px;height:30px"><div>I</div></td><td style="padding:0"><div>Q</div><div>R</div><div>S</div><div>T</div></td></tr></table><div>Z</div>"#,
            &[
                "G@0,0 H@0,30 Q@20,0 R@20,30 S@20,60",
                "I@0,39 T@20,0 Z@0,69",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:10px"></div><img style="width:20px;height:30px"><div>I</div></td><td style="padding:0"><div>Q</div><div>R</div><div>S</div><div>T</div></td></tr></table><div>Z</div>"#,
            &[
                "G@0,0 H@0,30 Q@20,0 R@20,30 S@20,60",
                "I@0,39 T@20,0",
                "Z@0,0",
            ],
        ),
    ]);
}

#[test]
fn an_atomic_inline_line_after_a_forced_break_in_the_cell_starts_the_next_page() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tr><td style="padding:0"><div>G</div><div style="break-after:page">H</div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,39 Z@0,69"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div style="break-after:page">G</div><img style="width:20px;height:30px"><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10", "I@0,49", "Z@0,0"],
        ),
    ]);
}

#[test]
fn an_empty_box_that_a_break_cuts_in_a_cell_grows_by_the_repeated_copies() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:20px"></div><div style="height:15px;width:20px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,5 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:65px;width:20px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,35", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:25px"></div><div><div style="height:10px;width:20px"></div></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "I@0,5 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div style="height:20px"></div><div style="height:55px;width:20px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10", "I@0,25 Z@0,55"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div style="height:20px"></div><div style="height:55px;width:20px;padding-bottom:5px"></div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10", "I@0,30 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div style="height:60px"></div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10", "J@0,20 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div style="height:20px"></div><div style="height:15px;width:20px"></div><div>I</div></td><td style="padding:0"><div>Q</div><div>R</div><div>S</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 Q@20,0 R@20,30 S@20,60", "I@0,5 Z@0,45"],
        ),
    ]);
}
