//! Inline `::before` and `::after` content in ruby content (CSS Ruby 1
//! §2.2). Such content goes with the content of its element: in a ruby base
//! or annotation, or in an inline box there, it is laid out with the rest of
//! the box, and that of the ruby container is base-level content of the
//! container, so the ruby keeps its bases and annotations.
//!
//! The expected border boxes were recorded from Chromium for the same markup
//! in an 800px by 600px viewport, with the body margin of 8px and Ahem lines
//! 10px tall in 20px tall lines, which leave room for the annotations above
//! the base text. Chromium scales the 5px annotation text by a few hundredths
//! of a pixel, so the boxes are compared within 0.05px.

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
fn inline_generated_content_in_ruby_content_keeps_the_ruby() {
    // `::before` and `::after` of annotations, bases, inline boxes in them,
    // `display: contents` boxes and the ruby container itself, with literal
    // text, quotes and counters: the annotation is as wide as its own text
    // with the generated text, above a base as wide as its own. White space
    // next to generated content, even that of an inline box in the base, is
    // not at the edge of an anonymous base, and
    // a ruby that is a float or a flex item takes its own generated content
    // as base-level content too.
    let cases: &[(&str, Rect)] = &[
        ("<style>rt::before{content:'('}</style><div style='line-height:20px'><ruby>aa<rt>bb</rt></ruby><span id=b>x</span></div>", (28.0, 13.0, 10.0, 10.0)),
        ("<style>rt::before{content:'('}</style><div style='line-height:20px'><ruby>aa<rt id=b>bbbb</rt></ruby></div>", (8.0, 8.0, 25.03, 5.0)),
        ("<style>rt::after{content:'zzzz'}</style><div style='line-height:20px'><ruby>a<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 25.03, 5.0)),
        ("<style>rb::before{content:'z'}</style><div style='line-height:20px'><ruby><rb>aa</rb><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>rb::after{content:'z'}</style><div style='line-height:20px'><ruby><rb>aa</rb><rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>rb::after{content:'z'}</style><div style='line-height:20px'><ruby><rb>aa</rb><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>.s::before{content:'zz'}</style><div style='line-height:20px'><ruby><span class=s>a</span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>.s::after{content:'zz'}</style><div style='line-height:20px'><ruby>q<span class=s>a</span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 39.98, 5.0)),
        ("<style>.s::before{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt id=b><span class=s>b</span></rt></ruby></div>", (8.0, 8.0, 15.03, 5.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>ruby::after{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 9.98, 5.0)),
        ("<style>ruby::after{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt>b</rt>c<rt id=b>d</rt></ruby></div>", (38.0, 8.0, 9.98, 5.0)),
        ("<style>rt::before{content:open-quote}rt::after{content:close-quote}</style><div style='line-height:20px'><ruby>aaaa<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 39.98, 5.0)),
        ("<style>rt::before{content:'('}rt::after{content:')'}</style><div style='line-height:20px'><ruby>aaaaaa<rt id=b>bb</rt></ruby></div>", (8.0, 8.0, 59.98, 5.0)),
        ("<style>.s::before{content:'zz'}</style><div style='line-height:20px'><ruby><span class=s style='display:contents'>a</span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>ruby{counter-reset:n 5}rt::before{content:counter(n)}</style><div style='line-height:20px'><ruby>aaaa<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 40.0, 5.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby> a<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 39.98, 5.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby> a<rt>b</rt></ruby><span id=b>x</span></div>", (48.0, 13.0, 10.0, 10.0)),
        ("<style>.s::after{content:'z'}</style><div style='line-height:20px'><ruby><span class=s style='display:contents'>a </span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>ruby::after{content:'zz'}</style><div style='line-height:20px'><ruby>a<rt>b</rt> </ruby><span id=b>x</span></div>", (48.0, 13.0, 10.0, 10.0)),
        ("<style>.s::after{content:'z'}</style><div style='line-height:20px'><ruby><span class=s>a </span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>.s::after{content:'z'}</style><div style='line-height:20px'><ruby><span class=s>a </span><rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>.s::before{content:'z'}</style><div style='line-height:20px'><ruby><span class=s> a</span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>.s::before{content:'z'}</style><div style='line-height:20px'><ruby><span class=s> a</span><rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>.s::after{content:'z'}</style><div style='line-height:20px'><ruby><span><span class=s>a </span></span><rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><ruby style='float:left'>a<rt id=b>b</rt></ruby></div>", (8.0, 8.0, 29.98, 5.0)),
        ("<style>ruby::after{content:'zz'}</style><div style='line-height:20px'><ruby style='float:left'>a<rt>b</rt></ruby><span id=b>x</span></div>", (38.0, 13.0, 10.0, 10.0)),
        ("<style>ruby::before{content:'zz'}</style><div style='line-height:20px'><div style='display:flex'><ruby>a<rt id=b>b</rt></ruby></div></div>", (8.0, 8.0, 29.98, 5.0)),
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
        .all(|(a, e)| (a - e).abs() <= 0.05);
        assert!(close, "{body}: {actual:?} vs {expected:?}");
    }
}

#[test]
fn a_container_annotation_of_only_generated_content_keeps_its_box() {
    // Chromium lays out no ruby text containers, so the box of a container
    // whose only content is the `::before` of a `display: contents` child
    // is pinned to that of the same container holding the text itself.
    for style in [
        "background:red",
        "position:relative;left:5px",
        "border:1px solid",
    ] {
        let generated = border_box(&format!(
            "<style>.s::before{{content:'abc'}}</style><div style='line-height:20px'>\
             <ruby>aaaa<rtc id=b style='{style}'><span class=s style='display:contents'>\
             </span></rtc></ruby></div>"
        ));
        let text = border_box(&format!(
            "<div style='line-height:20px'><ruby>aaaa<rtc id=b style='{style}'>abc</rtc>\
             </ruby></div>"
        ));
        assert_eq!(generated, text, "{style}");
    }
}
