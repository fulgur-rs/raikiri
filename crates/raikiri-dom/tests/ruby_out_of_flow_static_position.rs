//! The static position of an absolutely positioned box inside the content
//! of a ruby base or annotation (CSS Ruby 1 §2, CSS Position 3 §4.1): the box
//! is anchored where it is in that content, not at the end of its ruby
//! segment. A box in an annotation takes its inline position from the
//! annotation's line, placed over its base, and extends the way the text of
//! the annotation reads. The expected positions are Chromium's.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const ABS: &str = "<span id=x style='position:absolute;width:3px;height:3px'></span>";

/// The `(x, y)` of the box with id `x` in `body`, laid out in a relatively
/// positioned block with `style`.
fn position(style: &str, body: &str) -> (f32, f32) {
    let rect = rect(style, body);
    (rect.0, rect.1)
}

/// The `(x, y, width, height)` of the box with id `x` in `body`, laid out
/// in a relatively positioned block with `style`.
fn rect(style: &str, body: &str) -> (f32, f32, f32, f32) {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let body = body.replace("{abs}", ABS);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }} rt {{ font-size: 5px }}</style>\
         <div style=\"position: relative; {style}\">{body}</div>"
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
    let rect = page
        .fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some("x"))
        .unwrap_or_else(|| panic!("no box for {body}"))
        .rect();
    (rect.x, rect.y, rect.width, rect.height)
}

#[test]
fn box_in_a_base_is_anchored_between_its_text() {
    let cases = [
        ("<ruby><rb>AA{abs}BB</rb><rt>xxxx</rt></ruby>", 28.0),
        ("<ruby>AA{abs}BB<rt>xxxx</rt></ruby>", 28.0),
        ("<ruby><rb>{abs}AABB</rb><rt>xxxx</rt></ruby>", 8.0),
        ("QQ<ruby><rb>AA{abs}BB</rb><rt>xxxx</rt></ruby>", 48.0),
        (
            "<ruby><rb>AA<span>C{abs}D</span>BB</rb><rt>xxxx</rt></ruby>",
            38.0,
        ),
        // The base is centred under its wider annotation.
        (
            "<ruby><rb>AA{abs}BB</rb><rt>xxxxxxxxxxxxxxxxxxxx</rt></ruby>",
            58.0,
        ),
        // Between two segments, the box stays between them.
        ("<ruby>AA<rt>xx</rt>{abs}BB<rt>yy</rt></ruby>", 28.0),
        (
            "<ruby><rb>AA</rb><rt>xx</rt>{abs}<rb>BB</rb><rt>yy</rt></ruby>",
            28.0,
        ),
        // Between two bases of one segment, or after the last one, the box
        // is at the end of the base before it.
        (
            "<ruby><rb>AA</rb>{abs}<rb>BB</rb><rt>xxxx</rt></ruby>",
            28.0,
        ),
        ("<ruby><rb>AA</rb>{abs}BB<rt>xxxx</rt></ruby>", 28.0),
        ("<ruby><rb>AA</rb>{abs}<rt>xxxx</rt></ruby>", 28.0),
        ("<ruby><rb>AA</rb>{abs}</ruby>BB", 28.0),
        (
            "<ruby><rb>AA</rb>{abs}<rbc><rb>BB</rb></rbc><rtc><rt>xx</rt></rtc></ruby>",
            28.0,
        ),
        // In a base container, among its anonymous base text.
        (
            "<ruby><rbc><rb>AA</rb>Q{abs}Q</rbc><rtc><rt>xxxx</rt></rtc></ruby>",
            38.0,
        ),
        // In a ruby nested in a base, between the nested bases, whether the
        // outer annotation pairs with the nested bases or not.
        (
            "<ruby><rb><ruby>a<rt>x</rt>b{abs}c<rt>y</rt></ruby></rb><rt>zzzzzz</rt></ruby>",
            28.0,
        ),
        (
            "<ruby><ruby>a<rt>x</rt>b{abs}c<rt>y</rt></ruby><rt>zzzzzz</rt></ruby>",
            28.0,
        ),
        (
            "<ruby><ruby>a<rt>x</rt>{abs}b<rt>y</rt></ruby><rt>zzzzzz</rt></ruby>",
            23.0,
        ),
        (
            "<ruby><ruby>a<rt>x</rt>b<rt>y</rt></ruby>{abs}<rt>zzzzzz</rt></ruby>",
            38.0,
        ),
    ];
    for (body, x) in cases {
        assert_eq!(position("", body), (x, 8.0), "{body}");
    }
}

#[test]
fn box_after_a_base_is_anchored_after_its_generated_content() {
    let style = "<style>rb::after { content: 'ZZ' }</style>";
    let cases = [
        "<ruby><rb>AA</rb>{abs}<rt>x</rt></ruby>",
        "<ruby><rb>AA</rb>{abs}<rb>BB</rb><rt>x</rt></ruby>",
    ];
    for body in cases {
        let body = format!("{style}{body}");
        assert_eq!(position("", &body), (48.0, 8.0), "{body}");
    }
}

#[test]
fn box_in_an_annotation_is_anchored_in_the_annotation_line() {
    let cases = [
        // "xx" over the middle of the 40px base: 8 + 10 + 10.
        ("<ruby><rb>AAAA</rb><rt>xx{abs}yy</rt></ruby>", 28.0),
        (
            "<ruby style='ruby-position: under'><rb>AAAA</rb><rt>xx{abs}yy</rt></ruby>",
            28.0,
        ),
        (
            "<ruby><rb>AAAAAA</rb><rt>x<span>x{abs}y</span>y</rt></ruby>",
            38.0,
        ),
        // With another box in the paragraph, which finds all the anchors
        // of the lines at once.
        (
            "<ruby><rb>A<span style='position: absolute'></span>AAA</rb>\
             <rt>xx{abs}yy</rt></ruby>",
            28.0,
        ),
    ];
    for (body, x) in cases {
        assert_eq!(position("", body).0, x, "{body}");
    }
}

#[test]
fn box_in_right_to_left_ruby_extends_the_way_its_text_reads() {
    // The Latin text runs left to right in the right-to-left paragraph, so
    // the box starts at its anchor in both the base and the annotation.
    let cases = [
        ("<ruby><rb>AA{abs}BB</rb><rt>xxxx</rt></ruby>", 772.0),
        ("<ruby><rb>AAAA</rb><rt>xx{abs}yy</rt></ruby>", 772.0),
    ];
    for (body, x) in cases {
        assert_eq!(position("direction: rtl", body).0, x, "{body}");
    }
}

#[test]
fn box_in_vertical_ruby_is_anchored_along_the_line() {
    let cases = [
        "<ruby><rb>AA{abs}BB</rb><rt>xxxx</rt></ruby>",
        "<ruby><rb>AAAA</rb><rt>xx{abs}yy</rt></ruby>",
    ];
    for body in cases {
        let style = "writing-mode: vertical-rl; height: 200px";
        assert_eq!(position(style, body).1, 28.0, "{body}");
    }
}

#[test]
fn float_in_an_annotation_is_laid_out_in_the_line_of_the_bases() {
    // An annotation's line places inline content only: the float is set
    // aside to the base-level line and keeps its size there.
    let body = "<ruby><rb>AAAA</rb><rt>xx<span id=x style='float: left; width: 3px; \
                height: 3px'></span>yy</rt></ruby>BBBB";
    let (.., width, height) = rect("", body);
    assert_eq!((width, height), (3.0, 3.0));
    // The same for a float that a ruby nested in an annotation anchors
    // before its first segment or between two of its segments.
    let float = "<span id=x style='float: left; width: 3px; height: 3px'></span>";
    for nested in [
        format!("<ruby>{float}B<rt>b</rt></ruby>"),
        format!("<ruby>B<rt>b</rt>{float}C<rt>c</rt></ruby>"),
    ] {
        let body = format!("<ruby>A<rt>{nested}</rt></ruby>BB");
        let (.., width, height) = rect("", &body);
        assert_eq!((width, height), (3.0, 3.0), "{body}");
    }
    // The same in an annotation of a ruby nested in a base.
    let body = "<ruby><ruby>a<rt>x<span id=x style='float: left; width: 3px; height: 3px'>\
                </span></rt>b<rt>y</rt></ruby><rt>zzzzzz</rt></ruby>BB";
    let (.., width, height) = rect("", body);
    assert_eq!((width, height), (3.0, 3.0));
}
