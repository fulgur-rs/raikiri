//! A body row that a page break splits goes on below the copy of its table's
//! repeated header on each page it continues on: content of its cells that
//! the flow takes to the top of such a page, without crossing the end of the
//! page before, starts below the copy, as content that moves there across
//! the page end does, and so do the lines that a break forced inside a cell
//! sends there. A row whose cells stack blocks of lines that can move down
//! inside them splits there rather than moving whole to the next page.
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
fn content_that_starts_a_continuation_page_of_its_row_goes_below_the_header_copy() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div>H</div><div>I</div>J</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<div>F</div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@0,40 H@0,70", "I@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div><div>K</div><div>L</div><div>M</div></td></tr></table><div>Z</div>"#,
            &[
                "G@0,10 H@0,40 I@0,70",
                "J@0,10 K@0,40 L@0,70",
                "M@0,10 Z@0,40",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div style="height:0"></div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div><div>J</div></div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div style="border-top:2px solid">J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,12 Z@0,42"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td></tr></table><div>Z</div><div>Y</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Y@0,70 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td><td style="padding:0">X</td></tr></table>"#,
            &["G@0,10 H@0,40 I@0,70 X@20,10", "J@0,10"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tfoot><tr><td style="padding:0;height:5px"></td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 J@0,40", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tfoot><tr><td style="padding:0;height:5px"></td></tr></tfoot><tr><td style="padding:0">G<div>H</div>I<br>J<br>K</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 J@0,40", "K@0,10 Z@0,45"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div><div>K</div><div>L</div><div>M</div><div>N</div></td></tr></table><div>Z</div>"#,
            &[
                "G@0,10 H@0,40 I@0,70",
                "J@0,10 K@0,40 L@0,70",
                "M@0,10 N@0,40 Z@0,70",
            ],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div style="padding-top:5px">G</div><div>H</div><div>I</div><div style="padding-top:5px">J</div></td></tr></table><div>Z</div>"#,
            &["G@0,15 H@0,45", "I@0,10 J@0,45", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><ul style="margin:0;padding:0;list-style:none"><li>G</li><li>H</li><li>I</li><li>J</li></ul></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<br>H<br>I<div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td></tr></table>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10"],
        ),
        (
            r#"<div style="orphans:1;widows:1"><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J<br>K</div></td></tr></table><div>Z</div></div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 K@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div><span>J</span></div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div style="position:relative;top:5px">G</div><div>H</div><div>I</div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,15 H@0,40 I@0,70", "J@0,10 Z@0,40"],
        ),
    ]);
}

#[test]
fn lines_after_a_break_forced_in_a_cell_go_below_the_header_copy() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div style="break-after:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div style="break-after:page">H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div style="break-after:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div style="break-after:page">H</div>I<br>J</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 J@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<br>H<div style="break-after:page"></div>I</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div style="break-after:page">G</div>H<br>I</td></tr></table><div>Z</div>"#,
            &["G@0,10", "H@0,10 I@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div style="break-after:page">H</div><div style="break-after:page">I</div>J</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10", "J@0,10 Z@0,40"],
        ),
    ]);
}

#[test]
fn a_row_of_blocks_whose_lines_move_splits_below_the_header_copy() {
    assert_pages(&[
        (
            r#"<div style="height:30px"></div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H<div>I</div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,40 H@0,70", "I@0,10 J@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">A</td></tr><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["A@0,10 G@0,40 H@0,70", "I@0,10 Z@0,40"],
        ),
        (
            r#"<div>F</div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@0,40 H@0,70", "I@0,10 Z@0,40"],
        ),
        (
            r#"<div style="height:20px"></div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,30 H@0,60", "I@0,10 Z@0,40"],
        ),
        (
            r#"<div style="height:30px"></div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,40 H@0,70", "I@0,10 Z@0,40"],
        ),
        (
            r#"<div style="height:25px"></div><table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["G@0,35 H@0,65", "I@0,10 Z@0,40"],
        ),
    ]);
}

#[test]
fn a_table_that_repeats_only_a_footer_breaks_a_row_above_its_copy() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px">F</td></tr></tfoot><tr><td style="padding:0">G<div style="break-after:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30", "F@0,30 I@0,0 Z@0,60"],
        ),
        (
            r#"<table style="border-spacing:0"><tfoot><tr><td style="padding:0;height:10px">F</td></tr></tfoot><tr><td style="padding:0"><div>G</div><div>H</div><div>I</div><div>J</div></td></tr></table><div>Z</div>"#,
            &["G@0,0 H@0,30 I@0,60", "F@0,30 J@0,0 Z@0,60"],
        ),
    ]);
}

#[test]
fn a_run_right_below_the_header_copy_does_not_move_on_to_later_pages() {
    // The cell beside the one whose line moves holds a run after an empty
    // block: once below the copy on the next page, nothing comes before it
    // there, and it moves no further.
    let body = r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:20px"></td></tr></thead><tr><td style="padding:0"><div style="margin-top:3px">R</div><p style="margin:0">R</p>X</td><td style="padding:0"><div></div>H</td></tr></table>"#;
    assert_eq!(pages(body).len(), 2, "{body}");
}
