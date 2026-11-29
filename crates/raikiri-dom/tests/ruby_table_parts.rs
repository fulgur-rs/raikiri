//! Table parts in ruby content (CSS Ruby 1 §2.2). Ruby content is
//! inline-level, so a run of table parts there is wrapped in one anonymous
//! table, which is inlinized into an inline-level table: an atomic in the
//! line, with the parts laid out as one table inside it.
//!
//! The expected border boxes were recorded from Chromium for the same markup
//! in an 800px by 600px viewport, with the body margin of 8px and Ahem lines
//! 10px tall. Each cell has a 3px border, with separated borders.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// A border box `(x, y, width, height)`.
type Rect = (f32, f32, f32, f32);

/// The border box of `#b` in `body` on the first page.
fn border_box(body: &str) -> Rect {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("expected a complete layout");
    };
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    page.fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some("b"))
        .map(|fragment| {
            let rect = fragment.rect();
            (rect.x, rect.y, rect.width, rect.height)
        })
        .expect("a fragment for #b")
}

#[test]
#[rustfmt::skip]
fn table_parts_in_ruby_content_form_one_inline_level_table() {
    // Cells side by side, with white space or text between them, rows and
    // row groups, a caption, and a cell followed by inline content: in a ruby
    // container, in a base container and in a base outside a ruby, directly
    // or in inline boxes there.
    let cases: &[(&str, Rect)] = &[
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-cell;border:3px solid blue'>b1</span>x<span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</ruby></div>", (54.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-row-group'><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span></span>c</ruby></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</ruby></div>", (18.0, 18.0, 30.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-cell;border:3px solid blue'>b1</span>c<b id=b>d</b></ruby></div>", (54.0, 11.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span id=b style='display:table-cell;border:3px solid blue;vertical-align:top;font-size:20px;line-height:20px'>b2</span>c</ruby></div>", (18.0, 8.0, 46.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rbc></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rbc></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-cell;border:3px solid blue'>b1</span>x<span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rbc></ruby></div>", (54.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rbc></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rbc></ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-row-group'><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span></span>c</rbc></ruby></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rbc></ruby></div>", (18.0, 18.0, 30.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span style='display:table-cell;border:3px solid blue'>b1</span>c<b id=b>d</b></rbc></ruby></div>", (54.0, 11.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc>a<span id=b style='display:table-cell;border:3px solid blue;vertical-align:top;font-size:20px;line-height:20px'>b2</span>c</rbc></ruby></div>", (18.0, 8.0, 46.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span>x<span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb></div>", (54.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rb></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rb></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-row-group'><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span></span>c</rb></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb></div>", (18.0, 18.0, 30.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span>c<b id=b>d</b></rb></div>", (54.0, 11.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span id=b style='display:table-cell;border:3px solid blue;vertical-align:top;font-size:20px;line-height:20px'>b2</span>c</rb></div>", (18.0, 8.0, 46.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</span></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</span></ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></ruby></div>", (18.0, 18.0, 30.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></rbc></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</span></rbc></ruby></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</span></rbc></ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></rbc></ruby></div>", (18.0, 18.0, 30.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</i></span></rb></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</i></span></rb></div>", (44.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</i></span></rb></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</i></span></rb></div>", (18.0, 18.0, 30.0, 16.0)),
    ];
    for &(body, expected) in cases {
        assert_eq!(border_box(body), expected, "{body}");
    }
}

#[test]
#[rustfmt::skip]
fn table_parts_in_a_ruby_base_form_one_inline_level_table() {
    // The same parts in a base with an annotation. Only the inline position
    // and width are compared: Chromium lets the annotation stand above the
    // line, where raikiri grows the line to hold it.
    let cases: &[(&str, (f32, f32))] = &[
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb><rt>r</rt></ruby></div>", (44.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span> <span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb><rt>r</rt></ruby></div>", (44.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span>x<span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb><rt>r</rt></ruby></div>", (54.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rb><rt>r</rt></ruby></div>", (44.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-row'><span style='display:table-cell;border:3px solid blue'>b1</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span>c</rb><rt>r</rt></ruby></div>", (18.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-row-group'><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>b2</span></span></span>c</rb><rt>r</rt></ruby></div>", (18.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-caption'>cap</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb><rt>r</rt></ruby></div>", (18.0, 30.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span style='display:table-cell;border:3px solid blue'>b1</span>c<b id=b>d</b></rb><rt>r</rt></ruby></div>", (54.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rb>a<span id=b style='display:table-cell;border:3px solid blue;vertical-align:top;font-size:20px;line-height:20px'>b2</span>c</rb><rt>r</rt></ruby></div>", (18.0, 46.0)),
        ("<ruby><rb>x<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span><span id=b>c</span></rb><rt>r</rt></ruby>", (38.0, 10.0)),
    ];
    for &(body, expected) in cases {
        let (x, _, width, _) = border_box(body);
        assert_eq!((x, width), expected, "{body}");
    }
}

#[test]
#[rustfmt::skip]
fn the_content_of_a_table_column_is_not_rendered() {
    // A column or column group with text in it, among the parts of an
    // anonymous table in ruby content or in a block, and on its own.
    let cases: &[(&str, Rect)] = &[
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></ruby></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span>a<span style='display:table-column-group'>zz</span><b id=b>c</b></span></ruby></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</span></rbc></ruby></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><rbc><span>a<span style='display:table-column-group'>zz</span><b id=b>c</b></span></rbc></ruby></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</i></span></rb></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb><span><i>a<span style='display:table-column-group'>zz</span><b id=b>c</b></i></span></rb></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</ruby></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby>a<span style='display:table-column-group'>zz</span><b id=b>c</b></ruby></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</rb></div>", (18.0, 8.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><rb>a<span style='display:table-column-group'>zz</span><b id=b>c</b></rb></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'><span>a<span style='display:table-column-group'>zz</span><b id=b>c</b></span></div>", (18.0, 8.0, 10.0, 10.0)),
        ("<div style='font:10px/10px Ahem'>a<span style='display:table-column'>zz</span><span id=b style='display:table-cell;border:3px solid blue'>b2</span>c</div>", (8.0, 18.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'>a<span style='display:table-column-group'>zz</span><b id=b>c</b></div>", (8.0, 18.0, 10.0, 10.0)),
    ];
    for &(body, expected) in cases {
        assert_eq!(border_box(body), expected, "{body}");
    }
}

#[test]
#[rustfmt::skip]
fn rows_in_ruby_content_stack_in_one_inline_level_table() {
    // Two rows stack in one table: in an inline box with its own
    // `vertical-align`, which the table does not take, in a ruby with one,
    // in an inline box inside a `display: contents` box, in a button, which
    // is no inline box, and in vertical writing modes.
    let cases: &[(&str, Rect)] = &[
        ("<div style='font:10px/10px Ahem'><ruby>x<span style='vertical-align:10px'>a<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span></span></ruby></div>", (28.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby style='vertical-align:10px'>x<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span></ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><span style='display:contents'><span>a<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span></span></span></ruby></div>", (18.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><ruby><button style='font:10px/10px Ahem;padding:0;border:0'><span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span></button></ruby></div>", (8.0, 24.0, 26.0, 16.0)),
        ("<div style='font:10px/10px Ahem'><div style='writing-mode:vertical-rl;height:300px'><ruby>a<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span>c</ruby></div></div>", (8.0, 18.0, 16.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><div style='writing-mode:vertical-rl;height:300px'><rb>a<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span>c</rb></div></div>", (8.0, 18.0, 16.0, 26.0)),
        ("<div style='font:10px/10px Ahem'><div style='writing-mode:vertical-lr;height:300px'><rb>a<span style='display:table-row'><span  style='display:table-cell;border:3px solid blue'>bb</span></span><span style='display:table-row'><span id=b style='display:table-cell;border:3px solid blue'>bb</span></span>c</rb></div></div>", (24.0, 18.0, 16.0, 26.0)),
    ];
    for &(body, expected) in cases {
        assert_eq!(border_box(body), expected, "{body}");
    }
}

#[test]
#[rustfmt::skip]
fn white_space_beside_table_parts_in_ruby_content_is_dropped() {
    // White space between two parts, or after the last one, takes no room
    // in the line: around cells, rows and a comment, in an inline box in the
    // ruby and at the end of the ruby. White space before the first part,
    // after an inline-level table of the author's, before more text or in
    // `white-space: pre` stays.
    let cases: &[(&str, Rect)] = &[
        ("<ruby>x<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span><span id=b>c</span></ruby>", (38.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-cell'>a</span> <span id=b style='display:table-cell'>b</span>c</ruby>", (28.0, 8.0, 10.0, 10.0)),
        ("<ruby>x <span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span> <span id=b>c</span></ruby>", (48.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-row'><span style='display:table-cell'>a</span></span>\n <span style='display:table-row'><span style='display:table-cell'>b</span></span><span id=b>c</span></ruby>", (28.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span>y<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span><span id=b>c</span></span></ruby>", (48.0, 8.0, 10.0, 10.0)),
        ("<div style='width:30px'><ruby>x<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span><span id=b>c</span></ruby></div>", (8.0, 18.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span> </ruby><span id=b>c</span>", (38.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-cell'>a</span>   \n  <span style='display:table-cell'>b</span>  <span style='display:table-cell'>d</span><span id=b>c</span></ruby>", (48.0, 8.0, 10.0, 10.0)),
        ("<ruby style='white-space:pre'>x<span style='display:table-cell'>a</span> <span style='display:table-cell'>b</span><span id=b>c</span></ruby>", (48.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-cell'>a</span> c<span id=b>c</span></ruby>", (48.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:inline-table'>a</span> <span id=b>c</span></ruby>", (38.0, 8.0, 10.0, 10.0)),
        ("<ruby>x<span style='display:table-cell'>a</span> <!--c--> <span style='display:table-cell'>b</span><span id=b>c</span></ruby>", (38.0, 8.0, 10.0, 10.0)),
    ];
    for &(body, expected) in cases {
        assert_eq!(border_box(body), expected, "{body}");
    }
}
