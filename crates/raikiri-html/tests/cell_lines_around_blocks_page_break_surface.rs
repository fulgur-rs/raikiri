//! The lines of a table cell that lays out blocks among them break across
//! pages between the lines and the blocks, as the anonymous blocks that wrap
//! such lines do: the row splits there rather than moving whole to the next
//! page, the cells beside it keep their places, and the lines past the page
//! end, or past a break forced before or after a block, start the next page.
//! The first lines before a block keep their orphans, and the cell does the
//! same in a table inside a float.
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
fn lines_around_a_block_in_a_cell_break_between_them_at_the_page_end() {
    assert_pages(&[
        (
            r#"<div>F</div><table><tr><td>G<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div>H</div><div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G</div><div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G<div>H</div>I</div></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td><span>G<div>H</div>I</span></td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div>H<div>K</div>J</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,60 J@3,30 K@3,0", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div>H</div><div>I</div>J</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 J@3,30 Z@0,63"],
        ),
        (
            r#"<table><tr><td>G<div>H</div>I<br>J<br>K<br>L</td></tr></table><div>Z</div>"#,
            &["G@3,3 H@3,33", "I@3,0 J@3,30", "K@3,0 L@3,30 Z@0,63"],
        ),
    ]);
}

#[test]
fn a_break_forced_after_a_block_among_the_lines_of_a_cell_breaks_the_row() {
    assert_pages(&[
        (
            r#"<div style="width:40px">F<table><tr><td>G<div style="break-after:page">H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div style="width:40px"><div>F</div><table><tr><td>G<div style="break-after:page">H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div style="break-after:page">H</div>I</td><td>X<br>Y</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63 X@27,33 Y@27,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td><div>G</div><div style="break-after:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<span><div style="break-after:page">H</div></span>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 Z@0,33"],
        ),
        (
            r#"<div>F</div><table><tr><td style="padding:5px">G<div style="break-after:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@7,37 H@7,67", "I@7,0 Z@0,37"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div style="break-after:page">H</div>I</td></tr></table>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0"],
        ),
    ]);
}

#[test]
fn a_break_forced_before_a_block_among_the_lines_of_a_cell_breaks_the_row() {
    assert_pages(&[
        (
            r#"<div>F</div><table><tr><td>G<div style="break-before:page">H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33", "H@3,0 I@3,30 Z@0,63"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div>H</div>I<div style="break-before:page">J</div>K</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0", "J@3,0 K@3,30 Z@0,63"],
        ),
    ]);
}

#[test]
fn the_first_lines_of_a_cell_keep_their_orphans_before_a_block() {
    assert_pages(&[
        (
            r#"<div>F</div><div>F</div><table><tr><td>G<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 F@0,30 G@3,63", "H@3,0 I@3,30 Z@0,63"],
        ),
        (
            r#"<div>F</div><table><tr><td style="orphans:2">G<br>K<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 K@3,63", "H@3,0 I@3,30 Z@0,63"],
        ),
        (
            r#"<div>F</div><div style="height:5px"></div><table><tr><td style="orphans:2">G<br>K<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,38 K@3,68", "H@3,0 I@3,30 Z@0,63"],
        ),
        (
            r#"<div>F</div><table><tr><td style="widows:2">G<div>H</div>I<br>J</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 J@3,30 Z@0,63"],
        ),
        (
            r#"<div>F</div><table><tr><td style="orphans:2;widows:2">G<div>H</div>I<br>J<br>K</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 J@3,30 K@3,60", "Z@0,0"],
        ),
    ]);
}

#[test]
fn lines_around_a_block_in_a_cell_of_a_table_in_a_float_break_the_same_way() {
    assert_pages(&[
        (
            r#"<div style="float:left;width:40px"><div>F</div><table><tr><td>G<div>H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63 Z@40,0", "I@3,0"],
        ),
        (
            r#"<div style="float:left;width:40px"><div>F</div><table><tr><td><div>G</div><div>H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63 Z@40,0", "I@3,0"],
        ),
        (
            r#"<div style="float:left;width:40px"><div>F</div><table><tr><td>G<div style="break-after:page">H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63 Z@40,0", "I@3,0"],
        ),
        (
            r#"<div style="float:left;width:40px">F<table><tr><td>G<div>H</div>I</td></tr></table></div><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63 Z@40,0", "I@3,0"],
        ),
    ]);
}

#[test]
fn a_row_with_lines_around_a_block_breaks_below_a_repeated_header_and_before_later_rows() {
    assert_pages(&[
        (
            r#"<div>F</div><table><thead><tr><td>T</td></tr></thead><tr><td>G<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,67 T@3,33", "H@3,0 I@3,30 Z@0,63"],
        ),
        (
            r#"<table><thead><tr><td>T</td></tr></thead><tr><td>G<div>H</div>I<br>J<br>K</td></tr></table><div>Z</div>"#,
            &["G@3,37 H@3,67 T@3,3", "I@3,0 J@3,30 K@3,60", "Z@0,0"],
        ),
        (
            r#"<div>F</div><table><tr><td>G<div>H</div>I<br>J</td></tr><tr><td>K</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 J@3,30 K@3,64", "Z@0,0"],
        ),
    ]);
}

#[test]
fn lines_around_a_block_that_a_float_or_a_tall_row_holds_apart_break_as_chromium_does() {
    assert_pages(&[
        (
            r#"<div>F</div><table><tr><td>G<div>H</div>I<span style="float:left;width:100%;height:4px"></span>J</td></tr></table><div>Z</div>"#,
            &["F@0,0 G@3,33 H@3,63", "I@3,0 J@23,0 Z@0,37"],
        ),
        (
            r#"<div>F</div><div>F</div><div style="height:10px"></div><table style="border-spacing:0"><tr><td style="padding:0">G<div>H</div>I<br>J<br>K</td></tr></table><div>Z</div>"#,
            &["F@0,0 F@0,30 G@0,70", "H@0,0 I@0,30 J@0,60", "K@0,0 Z@0,30"],
        ),
    ]);
}

#[test]
fn lines_around_a_block_in_a_cell_go_below_the_copy_of_a_repeated_header() {
    assert_pages(&[
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">A</td></tr><tr><td style="padding:0">G<div>H</div></td><td style="padding:0">X<br>Y<br>W</td></tr></table><div>Z</div>"#,
            &["A@0,10 G@0,40 H@0,70 X@20,40 Y@20,70", "W@20,10 Z@0,40"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0;height:35px">A</td></tr><tr><td style="padding:0"><div>G</div>H<br>I</td></tr></table><div>Z</div>"#,
            &["A@0,13 G@0,45", "H@0,10 I@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0;height:35px">A</td></tr><tr><td style="padding:0">G<div>H</div>I</td></tr></table><div>Z</div>"#,
            &["A@0,13 G@0,45", "H@0,10 I@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0;height:35px">A</td></tr><tr><td style="padding:0">G<br>K<div>H</div></td></tr></table><div>Z</div>"#,
            &["A@0,13", "G@0,10 H@0,70 K@0,40", "Z@0,0"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div>H</div>I<br>J</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 J@0,40 Z@0,70"],
        ),
        (
            r#"<table style="border-spacing:0"><thead><tr><td style="padding:0;height:10px"></td></tr></thead><tr><td style="padding:0">G<div>H</div>I<br>J<br>K</td></tr><tr><td style="padding:0">L</td></tr></table><div>Z</div>"#,
            &["G@0,10 H@0,40", "I@0,10 J@0,40 K@0,70", "L@0,10 Z@0,40"],
        ),
    ]);
}
