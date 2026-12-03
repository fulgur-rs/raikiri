//! A margin that is a comparison function mixing lengths and percentages
//! (`min()` / `max()` / `clamp()`, CSS Values 4 §10.2) keeps its branches
//! until the containing block's inline size is known, then picks the winner
//! like Chromium does. Each expected box comes from Chromium on a 180px wide
//! page.

use raikiri_html::{
    LayoutOptions, LayoutStatus, RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// Border box `(x, y, width, height)` of the element `id` on the first page
/// of `body` laid out on a 180x160px page without margins.
fn rect(body: &str, id: &str) -> (f32, f32, f32, f32) {
    let html = format!(
        "<!doctype html><style>@page{{size:180px 160px;margin:0}}body{{margin:0}}</style>{body}"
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
        .find(|fragment| dom.attr(fragment.node(), "id") == Some(id))
        .unwrap_or_else(|| panic!("no fragment for {id}"));
    let r = fragment.rect();
    (r.x, r.y, r.width, r.height)
}

#[test]
fn block_margins_pick_the_winning_branch_against_the_containing_block() {
    for (style, expected) in [
        ("margin-left:max(3px, 5%)", (9.0, 0.0, 171.0, 10.0)),
        (
            "margin-left:clamp(1px, 10%, 30px)",
            (18.0, 0.0, 162.0, 10.0),
        ),
        (
            "margin-left:min(40px, 10%);width:max(30px, 50%)",
            (18.0, 0.0, 90.0, 10.0),
        ),
        ("margin-right:max(3px, 50%)", (0.0, 0.0, 90.0, 10.0)),
        ("margin-left:min(-3px, -5%)", (-9.0, 0.0, 189.0, 10.0)),
        (
            "margin-left:calc(max(1px, 5%) * 2)",
            (18.0, 0.0, 162.0, 10.0),
        ),
        (
            "margin-left:calc(10px + max(1px, 5%))",
            (19.0, 0.0, 161.0, 10.0),
        ),
        ("margin-left:max(1em, 5%)", (16.0, 0.0, 164.0, 10.0)),
        (
            "--m:max(3px, 5%);margin-left:var(--m)",
            (9.0, 0.0, 171.0, 10.0),
        ),
        // The block axis resolves percentages against the inline size too.
        (
            "margin-top:max(3px, 5%);border-top:1px solid",
            (0.0, 9.0, 180.0, 11.0),
        ),
        (
            "margin:max(3px, 5%) 0 0 max(3px, 5%);border-top:1px solid",
            (9.0, 9.0, 171.0, 11.0),
        ),
        (
            "margin-inline:max(3px, 5%) min(40px, 20%);margin-block:max(2px, 5%) 0;\
             border-top:1px solid",
            (9.0, 9.0, 135.0, 11.0),
        ),
        (
            "width:50px;margin-left:auto;margin-right:max(3px, 5%)",
            (121.0, 0.0, 50.0, 10.0),
        ),
    ] {
        let body = format!(r#"<div id=w style="{style}"><div style="height:10px"></div></div>"#);
        assert_eq!(rect(&body, "w"), expected, "{style}");
    }
}

#[test]
fn comparison_margins_place_items_floats_tables_and_positioned_boxes() {
    for (body, id, expected) in [
        (
            r#"<div style="display:flex"><div style="height:10px;width:10px;margin-left:max(3px, 5%)"></div><div id=t style="height:10px;width:10px;margin-left:clamp(1px, 10%, 30px)"></div></div>"#,
            "t",
            (37.0, 0.0, 10.0, 10.0),
        ),
        (
            r#"<div style="display:grid;grid-template-columns:100px 80px"><div id=s style="height:10px;margin-left:max(3px, 5%)"></div><div style="height:10px"></div></div>"#,
            "s",
            (5.0, 0.0, 95.0, 10.0),
        ),
        (
            r#"<div><div style="float:left;height:10px;width:10px;margin-left:max(3px, 5%)"></div><div id=t style="float:left;height:10px;width:10px;margin-left:max(3px, 5%)"></div></div>"#,
            "t",
            (28.0, 0.0, 10.0, 10.0),
        ),
        (
            r#"<table id=w style="border-spacing:0;margin-left:max(3px, 5%)"><tr><td style="padding:0;width:10px;height:10px"></td></tr></table>"#,
            "w",
            (9.0, 0.0, 10.0, 10.0),
        ),
        (
            r#"<div style="position:relative;height:50px"><div id=s style="position:absolute;left:0;top:0;width:10px;height:10px;margin-left:max(3px, 5%);margin-top:max(1px, 10%)"></div></div>"#,
            "s",
            (9.0, 18.0, 10.0, 10.0),
        ),
        (
            r#"<div style="position:relative;width:100px;height:50px"><div id=w style="position:absolute;left:0;right:0;width:20px;margin-left:auto;margin-right:max(3px, 10%);height:10px"></div></div>"#,
            "w",
            (70.0, 0.0, 20.0, 10.0),
        ),
        (
            r#"<div style="direction:rtl"><div id=w style="margin-inline-start:max(3px, 5%);height:10px;width:20px"></div></div>"#,
            "w",
            (151.0, 0.0, 20.0, 10.0),
        ),
        (
            r#"<div style="writing-mode:vertical-rl;height:100px;width:100px"><div id=w style="margin-top:max(3px, 10%);width:10px;height:10px"></div></div>"#,
            "w",
            (90.0, 10.0, 10.0, 10.0),
        ),
        // A column resolves the percentage against the column width.
        (
            r#"<div style="columns:2;column-gap:0"><div id=s style="height:10px;margin-left:max(3px, 10%)"></div></div>"#,
            "s",
            (9.0, 0.0, 81.0, 5.0),
        ),
    ] {
        assert_eq!(rect(body, id), expected, "{body}");
    }
}

/// Line layout takes only a linear `px + percent` inline edge, so the
/// percentage branches of a comparison margin on a non-atomic inline box
/// resolve against zero: `max(3px, 5%)` is 3px, where Chromium uses 9px. The
/// box still lays out instead of failing the paragraph.
#[test]
fn inline_box_comparison_margin_resolves_percentages_against_zero() {
    let span = |style: &str| {
        rect(
            &format!(
                r#"<div style="font:10px/10px monospace">ab<span id=s style="{style}">cd</span>ef</div>"#
            ),
            "s",
        )
    };
    let plain = span("");
    let compared = span("margin-left:max(3px, 5%)");
    assert_eq!(compared.0 - plain.0, 3.0);
    let negative = span("margin-left:min(-2px, 5%)");
    assert_eq!(negative.0 - plain.0, -2.0);
}
