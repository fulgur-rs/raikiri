//! A padding that is a comparison function mixing lengths and percentages
//! (`min()` / `max()` / `clamp()`, CSS Values 4 §10.2) keeps its branches
//! until the containing block's inline size is known, then picks the winner
//! like Chromium does. A negative result clamps to zero (CSS Values 4
//! §10.12). Each expected box comes from Chromium on a 180px wide page.

use raikiri_html::{
    LayoutOptions, LayoutStatus, RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// Border boxes `(x, y, width, height)` of `#w`, styled by `style`, and of
/// its 10px tall child `#a`, laid out on a 180x160px page without margins.
fn rects(style: &str) -> [(f32, f32, f32, f32); 2] {
    let html = format!(
        "<!doctype html><style>@page{{size:180px 160px;margin:0}}body{{margin:0}}\
         .a{{height:10px}}</style><div id=w style=\"{style}\"><div id=a class=a></div></div>"
    );
    let resources = RenderResources::new();
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    let page = result.page(0).expect("page");
    let dom = page.dom();
    ["w", "a"].map(|id| {
        let fragment = page
            .fragments()
            .find(|fragment| dom.attr(fragment.node(), "id") == Some(id))
            .unwrap_or_else(|| panic!("no fragment for {id} with {style}"));
        let r = fragment.rect();
        (r.x, r.y, r.width, r.height)
    })
}

#[test]
fn paddings_pick_the_winning_branch_against_the_containing_block() {
    for (style, expected) in [
        (
            "padding-left:max(3px, 5%)",
            [(0.0, 0.0, 180.0, 10.0), (9.0, 0.0, 171.0, 10.0)],
        ),
        (
            "padding-left:clamp(1px, 10%, 30px)",
            [(0.0, 0.0, 180.0, 10.0), (18.0, 0.0, 162.0, 10.0)],
        ),
        // The block axis resolves percentages against the inline size too.
        (
            "padding-top:max(3px, 5%)",
            [(0.0, 0.0, 180.0, 19.0), (0.0, 9.0, 180.0, 10.0)],
        ),
        (
            "padding-right:max(3px, 50%)",
            [(0.0, 0.0, 180.0, 10.0), (0.0, 0.0, 90.0, 10.0)],
        ),
        (
            "padding-bottom:max(3px, 5%)",
            [(0.0, 0.0, 180.0, 19.0), (0.0, 0.0, 180.0, 10.0)],
        ),
        // A negative winner clamps to zero.
        (
            "padding-left:min(-3px, 5%)",
            [(0.0, 0.0, 180.0, 10.0), (0.0, 0.0, 180.0, 10.0)],
        ),
        (
            "padding-left:calc(max(1px, 5%) + 2px)",
            [(0.0, 0.0, 180.0, 10.0), (11.0, 0.0, 169.0, 10.0)],
        ),
        (
            "padding-left:min(2em, 10%)",
            [(0.0, 0.0, 180.0, 10.0), (18.0, 0.0, 162.0, 10.0)],
        ),
        (
            "padding:max(3px, 5%)",
            [(0.0, 0.0, 180.0, 28.0), (9.0, 9.0, 162.0, 10.0)],
        ),
        (
            "padding-inline:max(3px,5%) min(40px,20%);padding-block:max(2px,5%) 0",
            [(0.0, 0.0, 180.0, 19.0), (9.0, 9.0, 135.0, 10.0)],
        ),
        (
            "direction:rtl;padding-inline-start:max(3px,5%)",
            [(0.0, 0.0, 180.0, 10.0), (0.0, 0.0, 171.0, 10.0)],
        ),
        (
            "--p:max(3px,5%);padding-left:var(--p)",
            [(0.0, 0.0, 180.0, 10.0), (9.0, 0.0, 171.0, 10.0)],
        ),
        // A box narrower than its containing block still resolves against
        // the containing block.
        (
            "width:100px;padding-left:max(3px,10%)",
            [(0.0, 0.0, 118.0, 10.0), (18.0, 0.0, 100.0, 10.0)],
        ),
    ] {
        assert_eq!(rects(style), expected, "{style}");
    }
}

#[test]
fn comparison_paddings_apply_in_every_formatting_context() {
    for (style, expected) in [
        (
            "display:flex;padding-left:max(3px,5%)",
            [(0.0, 0.0, 180.0, 10.0), (9.0, 0.0, 0.0, 10.0)],
        ),
        (
            "display:grid;padding-left:max(3px,5%)",
            [(0.0, 0.0, 180.0, 10.0), (9.0, 0.0, 171.0, 10.0)],
        ),
        (
            "position:absolute;top:0;left:0;width:100px;padding-left:max(3px,10%)",
            [(0.0, 0.0, 118.0, 10.0), (18.0, 0.0, 100.0, 10.0)],
        ),
        (
            "float:left;width:100px;padding-left:max(3px,10%)",
            [(0.0, 0.0, 118.0, 10.0), (18.0, 0.0, 100.0, 10.0)],
        ),
        (
            "display:table;width:100px;padding-left:max(3px,5%)",
            [(0.0, 0.0, 109.0, 10.0), (9.0, 0.0, 100.0, 10.0)],
        ),
        // `#a` splits across both 81px columns; Chromium reports the union
        // of the two fragments (162px wide), this is the first one.
        (
            "columns:2;column-gap:0;padding-left:max(3px,10%)",
            [(0.0, 0.0, 180.0, 5.0), (18.0, 0.0, 81.0, 5.0)],
        ),
    ] {
        assert_eq!(rects(style), expected, "{style}");
    }
}

/// Border box `(x, width)` of `#s` in a line of text where `#s` is styled by
/// `style`.
fn inline_span(style: &str) -> (f32, f32) {
    let html = format!(
        "<!doctype html><style>@page{{size:180px 160px;margin:0}}body{{margin:0}}</style>\
         <div style=\"font:10px/10px monospace\">ab<span id=s style=\"{style}\">cd</span>ef</div>"
    );
    let resources = RenderResources::new();
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    let page = result.page(0).expect("page");
    let dom = page.dom();
    let fragment = page
        .fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some("s"))
        .unwrap_or_else(|| panic!("no fragment for #s with {style}"));
    let r = fragment.rect();
    (r.x, r.width)
}

#[test]
fn inline_comparison_paddings_keep_their_length_branches() {
    // Chromium makes `max(3px, -5%)` 3px on an inline box, as its percentage
    // branch is negative for any containing block.
    assert_eq!(
        inline_span("padding-left:max(3px, -5%)"),
        inline_span("padding-left:3px")
    );
}
