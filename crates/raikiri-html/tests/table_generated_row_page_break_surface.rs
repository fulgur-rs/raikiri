//! The `::before` and `::after` of a table or a row group that stand alone in
//! an anonymous row are rows of the table for the page break: such a row moves
//! to the next page when it crosses the page end, follows the rows before it
//! that move on, and keeps the breaks around it that the rows keep. Where each
//! glyph falls is what Chromium prints for the same documents on pages 100px
//! square, with Ahem glyphs of 20px on lines of 30px.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// Lays out `body` on the pages and with the font of the Chromium documents.
fn lay_out(body: &str) -> DocumentLayout {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:100px 100px;margin:0}} body{{margin:0;font:20px/30px Ahem}} td{{padding:0}} table{{border-spacing:0}} .b::before{{content:\"B\"}} .k::before{{content:\"B\";display:block}} .q::after{{content:\"Q\"}} .m::after{{content:\"QQQ QQQ\"}}</style><body>{body}</body>"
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
}

/// The page, glyph and glyph top of every word of text in `body`, sorted, as
/// `(page,glyph,top)` items joined by spaces.
fn glyph_tops(body: &str) -> String {
    let result = lay_out(body);
    let mut tops = Vec::new();
    for index in 0..result.page_count() {
        let page = result.page(index).unwrap();
        for run in page.text_runs() {
            for word in run.text.split_whitespace() {
                let glyph = word.chars().next().unwrap();
                tops.push((index, glyph, (run.origin.1 - run.ascent).round() as i32));
            }
        }
    }
    tops.sort_unstable();
    tops.iter()
        .map(|(page, glyph, top)| format!("({page},{glyph},{top})"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The `::after` row of a table, or of a row group, that crosses the page end
/// moves to the next page alone, below the rows that stay; when the last row
/// moves on, it follows that row.
#[test]
fn a_row_after_the_rows_moves_on_alone() {
    for (body, expected) in [
        (
            r#"<div style="height:20px">Y</div><table class=q><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:30px">Y</div><table class=q><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,35) (0,S,65) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:50px">Y</div><table class=q><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,55) (0,Y,5) (1,Q,35) (1,S,5) (1,Z,65)",
        ),
        (
            r#"<div style="height:20px">Y</div><table><tbody class=q><tr><td>R<tr><td>S</tbody></table><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:50px">Y</div><table><tbody class=q><tr><td>R<tr><td>S</tbody></table><div>Z</div>"#,
            "(0,R,55) (0,Y,5) (1,Q,35) (1,S,5) (1,Z,65)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class="b q"><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,B,25) (0,R,55) (0,Y,5) (1,Q,35) (1,S,5) (1,Z,65)",
        ),
        (
            r#"<div style="height:40px">Y</div><table class="b q"><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,B,45) (0,R,75) (0,Y,5) (1,Q,35) (1,S,5) (1,Z,65)",
        ),
        (
            r#"<div style="height:10px">Y</div><table class=q style="border:5px solid"><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,20) (0,S,50) (0,Y,5) (1,Q,5) (1,Z,40)",
        ),
        (
            r#"<div style="height:10px">Y</div><table class=q style="border-spacing:0 5px"><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,20) (0,S,55) (0,Y,5) (1,Q,5) (1,Z,40)",
        ),
        (
            r#"<div style="padding-top:10px"><div style="height:10px">Y</div><table class=q><tr><td>R<tr><td>S</table></div><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,15) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:50px">Y</div><table class=m><tr><td>R</table><div>Z</div>"#,
            "(0,R,55) (0,Y,5) (1,Q,5) (1,Q,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:80px">Y</div><table class=b></table><div>Z</div>"#,
            "(0,Y,5) (1,B,5) (1,Z,35)",
        ),
    ] {
        assert_eq!(glyph_tops(body), expected, "{body}");
    }
}

/// The `::before` row of a table below a header group or a caption, or of a
/// later row group, is a row of its own, which moves on when it crosses the
/// page end. Below a header group that repeats, it is the first body row,
/// which keeps the header on its page.
#[test]
fn a_row_after_a_header_or_caption_is_a_row() {
    for (body, expected) in [
        (
            r#"<div style="height:50px">Y</div><table class=b><thead><tr><td>T</thead><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,T,55) (0,Y,5) (1,B,5) (1,R,35) (1,S,65) (2,Z,5)",
        ),
        (
            r#"<div style="height:50px">Y</div><table class=k><thead><tr><td>T</thead><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,T,55) (0,Y,5) (1,B,5) (1,R,35) (1,S,65) (2,Z,5)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class=b><caption>C</caption><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,B,55) (0,C,25) (0,Y,5) (1,R,5) (1,S,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:50px">Y</div><table><tbody><tr><td>R</tbody><tbody class=b><tr><td>S</tbody></table><div>Z</div>"#,
            "(0,R,55) (0,Y,5) (1,B,5) (1,S,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:40px">Y</div><table class=b><thead><tr><td style="line-height:20px">T</thead><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,B,65) (0,T,40) (0,Y,5) (1,R,25) (1,S,55) (1,T,0) (2,Z,5)",
        ),
        (
            r#"<div style="height:50px">Y</div><table class=b><thead><tr><td style="line-height:20px">T</thead><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,B,75) (0,T,50) (0,Y,5) (1,R,25) (1,S,55) (1,T,0) (2,Z,5)",
        ),
    ] {
        assert_eq!(glyph_tops(body), expected, "{body}");
    }
}

/// The `::after` row is the last row of the table for the breaks around it: a
/// group that avoids breaks inside it holds it, a box after the table that
/// avoids a break before it goes with it alone, and a footer group stays
/// below it. When the run of boxes that avoid breaks between them moves on,
/// the table grows by as much as the row moved, and the boxes after it
/// follow; the edges of a block around the table and a float holding it end
/// below it too. A box out of the flow of the group takes no place among its
/// rows, and the row of a footer group of generated content alone is the
/// footer. The table's own `::after` row below that of its last row group is
/// the one that moves on with the edges.
#[test]
fn a_row_after_the_rows_keeps_its_ties() {
    for (body, expected) in [
        (
            r#"<div style="height:20px">Y</div><table><tbody class=q style="break-inside:avoid"><tr><td>R<tr><td>S</tbody></table><div>Z</div>"#,
            "(0,Y,5) (1,Q,65) (1,R,5) (1,S,35) (2,Z,5)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class=q><tr><td>R<tr><td>S</table><div style="break-before:avoid">Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class=q><tr><td>R<tr><td>S<tfoot><tr><td>F</tfoot></table><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,F,35) (1,Q,5) (1,Z,65)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class=q><tr><td>R<tr><td>S<tfoot><tr><td style="line-height:20px">F</tfoot></table><div>Z</div>"#,
            "(0,F,80) (0,R,25) (0,S,55) (0,Y,5) (1,F,30) (1,Q,5) (1,Z,55)",
        ),
        (
            r#"<div style="height:10px">Y</div><table class=q><tr><td>R<tr><td>S</table><div style="break-before:avoid">Z</div>"#,
            "(0,R,15) (0,S,45) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:10px">Y</div><div><table class=q><tr><td>R<tr><td>S</table></div><div style="break-before:avoid">Z</div><div>W</div>"#,
            "(0,R,15) (0,S,45) (0,Y,5) (1,Q,5) (1,W,65) (1,Z,35)",
        ),
        (
            r#"<div style="height:10px">Y</div><table><tbody class=q><tr><td>R<tr><td>S</tbody></table><div style="break-before:avoid">Z</div>"#,
            "(0,R,15) (0,S,45) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:40px">Y</div><table class=b><tr><td>R</table><div style="break-before:avoid">Z</div>"#,
            "(0,B,45) (0,Y,5) (1,R,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:10px">Y</div><table class=m style="break-after:avoid"><tr><td>R</table><div>Z</div>"#,
            "(0,R,15) (0,Y,5) (1,Q,5) (1,Q,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:20px">Y</div><table class=q style="break-after:avoid"><tr><td>R<tr><td>S</table><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:10px">Y</div><div style="padding-bottom:10px;border-bottom:5px solid"><table class=q><tr><td>R<tr><td>S</table></div><div>Z</div>"#,
            "(0,R,15) (0,S,45) (0,Y,5) (1,Q,5) (1,Z,50)",
        ),
        (
            r#"<div style="height:20px">Y</div><div style="float:left"><table class=q><tr><td>R<tr><td>S</table></div><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (0,Z,25) (1,Q,5)",
        ),
        (
            r#"<div style="height:20px">Y</div><table><tr><td>R<tfoot class=b><tr><td>F</tfoot></table><div>Z</div>"#,
            "(0,R,25) (0,Y,5) (1,B,5) (1,F,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:50px">Y</div><div style="display:table"><div class=q style="display:table-row-group;position:relative"><div style="position:absolute;top:150px">A</div><div style="display:table-row"><div style="display:table-cell">R</div></div><div style="display:table-row"><div style="display:table-cell">S</div></div></div></div>"#,
            "(0,R,55) (0,Y,5) (1,Q,35) (1,S,5) (2,A,5)",
        ),
        (
            r#"<div style="height:10px">Y</div><table><tr><td>R<tr><td>S<tfoot class=q></tfoot></table><div style="break-before:avoid">Z</div>"#,
            "(0,R,15) (0,S,45) (0,Y,5) (1,Q,5) (1,Z,35)",
        ),
        (
            r#"<div style="height:0px">Y</div><table class=m style="break-after:avoid;orphans:1;widows:1"><tr><td>R</table><div>Z</div>"#,
            "(0,R,5) (0,Y,5) (1,Q,5) (1,Q,35) (1,Z,65)",
        ),
        (
            r#"<div style="height:10px">Y</div><div style="padding-bottom:10px;border-bottom:5px solid"><table class=q><tbody class=q><tr><td>R</tbody></table></div><div>Z</div>"#,
            "(0,Q,45) (0,R,15) (0,Y,5) (1,Q,5) (1,Z,50)",
        ),
        (
            r#"<div style="height:0px">Y</div><div style="padding-bottom:20px"><table class=q><tbody class=q><tr><td>R</tbody></table></div><div>Z</div>"#,
            "(0,Q,35) (0,R,5) (0,Y,5) (1,Q,5) (1,Z,55)",
        ),
    ] {
        assert_eq!(glyph_tops(body), expected, "{body}");
    }
}

/// A row that starts below the end of a box that clips the table is no place
/// to break at: the rows above it and the box after the clipping box keep
/// their places. The clipped row's glyphs, drawn outside the clip, are left
/// out.
#[test]
fn a_row_below_the_clip_takes_no_part() {
    for (body, expected) in [
        (
            r#"<div style="height:0px">Y</div><div style="height:60px;overflow:hidden"><table class=q><tr><td>R<tr><td>S</table></div><div>Z</div>"#,
            "(0,R,5) (0,S,35) (0,Y,5) (0,Z,65)",
        ),
        (
            r#"<div style="height:20px">Y</div><div style="height:60px;overflow:hidden"><table class=q><tr><td>R<tr><td>S</table></div><div>Z</div>"#,
            "(0,R,25) (0,S,55) (0,Y,5) (1,Z,5)",
        ),
    ] {
        let tops = glyph_tops(body)
            .split(' ')
            .filter(|item| !item.contains(",Q,"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(tops, expected, "{body}");
    }
}
