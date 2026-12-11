//! List markers of items in a vertical writing mode. An outside marker sits
//! beside the item's first line without adding to its block size, and an
//! inside `disc`, `circle` or `square` bullet is as long along the line as
//! in a horizontal one, whatever baseline the vertical line is aligned on.
//!
//! The expected border boxes were recorded from Chromium for the same markup
//! in an 800px by 600px viewport, with the body margin of 8px and Ahem lines
//! 10px tall.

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
         body {{ margin: 8px; font: 10px/10px Ahem }} div {{ box-sizing: border-box }}</style>{body}"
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
fn a_vertical_list_item_is_as_long_and_as_wide_as_in_chromium() {
    #[rustfmt::skip]
    let cases: &[(&str, Rect)] = &[
        ("<ul style='writing-mode:vertical-lr;margin:0;padding:0 0 0 0'><li id=b style='margin-top:40px'>xxxx yy</li></ul>", (8.0, 48.0, 10.0, 70.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:disc'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:decimal'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:\"ab\"'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:none'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;font:20px/20px Ahem'><li id=b>x</li></ul>", (28.0, 48.0, 20.0, 20.0)),
        ("<ul style='writing-mode:vertical-lr;line-height:30px'><li id=b>x</li></ul>", (18.0, 48.0, 30.0, 10.0)),
        ("<ul style='writing-mode:vertical-rl'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:\"a\"'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;list-style-type:square'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:sideways-lr'><li id=b>x</li></ul>", (18.0, 8.0, 10.0, 10.0)),
        ("<style>li::marker{font-size:5px}</style><ul style='writing-mode:vertical-lr'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<style>li::marker{font-size:30px}</style><ul style='writing-mode:vertical-lr'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr'><li id=b></li></ul>", (18.0, 48.0, 10.0, 0.0)),
        ("<ul style='writing-mode:vertical-lr'><li id=b style='font-size:20px'>x</li></ul>", (18.0, 48.0, 10.0, 20.0)),
        ("<ul style='writing-mode:vertical-lr;text-orientation:sideways'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<ul style='writing-mode:vertical-lr;text-orientation:upright'><li id=b>x</li></ul>", (18.0, 48.0, 10.0, 10.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-rl'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr;font-size:20px'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 166.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr;font-size:30px;line-height:1'>xxxx yy</div></div>", (8.0, 8.0, 30.0, 249.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr;list-style-type:square'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:sideways-lr'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr;text-orientation:sideways'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div><div id=b style='display:list-item;list-style-position:inside;writing-mode:vertical-lr;text-orientation:upright'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 84.0)),
        ("<div style='writing-mode:vertical-rl'><div id=b style='display:list-item;list-style-position:inside;font-size:17px'>xxxx yy</div></div>", (8.0, 8.0, 10.0, 142.0)),
    ];
    for &(body, expected) in cases {
        let actual = border_box(body);
        let close = [
            (actual.0, expected.0),
            (actual.1, expected.1),
            (actual.2, expected.2),
            (actual.3, expected.3),
        ]
        .iter()
        .all(|(a, e)| (a - e).abs() < 0.01);
        assert!(close, "{body}: {actual:?}, expected {expected:?}");
    }
}
