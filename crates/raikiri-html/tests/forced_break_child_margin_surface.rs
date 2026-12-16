//! The margin above a box that starts a page after a forced break, when it
//! comes from the first child that collapses through the box. The positions
//! are the ones Chromium prints for the same documents.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// Ahem's ascent is 0.8em, which puts the top of a 20px glyph 16px above the
/// baseline.
const ASCENT: f32 = 16.0;

/// A forced break after a 30px block.
const BREAK: &str = "<div style='break-after:page;height:30px'>a</div>";
/// Two lines of two words.
const TEXT: &str = "XX XX XX XX";

/// The page, left edge and top of every line of text but the lead-in `a`.
fn lines(body: &str) -> Vec<(u32, f32, f32)> {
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
         body{{margin:0;font:20px/30px Ahem}}</style><body>{body}</body>"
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
    let mut lines = Vec::new();
    for index in 0..4 {
        let Some(page) = result.page(index) else {
            continue;
        };
        for run in page.text_runs().into_iter().filter(|run| run.owns_text) {
            if run.text.trim_end() != "a" {
                lines.push((index, run.origin.0, run.origin.1 - ASCENT));
            }
        }
    }
    lines
}

/// The lines of `TEXT` in a box styled `outer` after the forced break, holding
/// a box styled `inner`.
fn wrapped(outer: &str, inner: &str) -> Vec<(u32, f32, f32)> {
    lines(&format!(
        "{BREAK}<div style='{outer}'><div style='{inner}'>{TEXT}</div></div>"
    ))
}

#[test]
fn the_margin_of_a_first_child_stays_above_the_box_after_a_forced_break() {
    // The 10px margin of the child collapses through its parent, so it sits
    // above the parent as the parent's own margin would: the same positions
    // as a margin on the parent.
    let own = lines(&format!("{BREAK}<div style='margin-top:10px'>{TEXT}</div>"));
    assert_eq!(own, [(1, 0.0, 15.0), (1, 0.0, 45.0)]);
    assert_eq!(wrapped("", "margin-top:10px"), own);
    // Through two levels.
    let deep = lines(&format!(
        "{BREAK}<div><div><div style='margin-top:10px'>{TEXT}</div></div></div>"
    ));
    assert_eq!(deep, own);
}

#[test]
fn the_largest_margin_of_the_box_and_its_first_child_stays_above_it() {
    let expected = [(1, 0.0, 15.0), (1, 0.0, 45.0)];
    assert_eq!(wrapped("margin-top:5px", "margin-top:10px"), expected);
    assert_eq!(wrapped("margin-top:10px", "margin-top:5px"), expected);
    // A negative margin is added to the largest positive one.
    assert_eq!(
        wrapped("margin-top:10px", "margin-top:-5px"),
        [(1, 0.0, 10.0), (1, 0.0, 40.0)]
    );
}

#[test]
fn a_margin_that_does_not_collapse_through_the_box_stays_inside_it() {
    // The padding keeps the child's margin below the box's top edge, and an
    // overflow other than visible makes the box contain it.
    assert_eq!(
        wrapped("padding-top:1px", "margin-top:10px"),
        [(1, 0.0, 16.0), (1, 0.0, 46.0)]
    );
    assert_eq!(
        wrapped("overflow:hidden", "margin-top:10px"),
        [(1, 0.0, 15.0), (1, 0.0, 45.0)]
    );
}

#[test]
fn the_margin_of_a_first_child_stays_above_a_box_with_its_own_break_before() {
    let wrapped = lines(&format!(
        "<div style='height:30px'>a</div>\
         <div style='break-before:page'><div style='margin-top:10px'>{TEXT}</div></div>"
    ));
    assert_eq!(wrapped, [(1, 0.0, 15.0), (1, 0.0, 45.0)]);
}

#[test]
fn an_unforced_break_still_cuts_the_margin_of_a_first_child() {
    let unforced = lines(&format!(
        "<div style='height:90px'>a</div>\
         <div><div style='margin-top:10px'>{TEXT}</div></div>"
    ));
    assert_eq!(unforced, [(1, 0.0, 5.0), (1, 0.0, 35.0)]);
}

#[test]
fn the_margin_of_a_first_child_stays_above_the_box_beside_a_float() {
    let beside = lines(&format!(
        "{BREAK}<div style='float:left;width:40px;height:50px'></div>\
         <div><div style='margin-top:10px'>{TEXT}</div></div>"
    ));
    assert_eq!(beside, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
}

#[test]
fn a_sibling_after_the_box_follows_the_margin_of_its_first_child() {
    let next = lines(&format!(
        "{BREAK}<div><div style='margin-top:10px;height:20px'></div></div><div>XX XX</div>"
    ));
    assert_eq!(next, [(1, 0.0, 35.0)]);
}

#[test]
fn the_margins_after_an_empty_first_child_join_the_margin_above_the_box() {
    // An empty child lets its margins collapse through it, so the margin of
    // the box after it meets the top edge of the parent too, and the largest
    // margin of them all stays above the parent.
    let after = |empty: &str, next: &str| {
        lines(&format!(
            "{BREAK}<div><div style='height:0;{empty}'></div>\
             <div style='height:20px;{next}'>X</div></div>"
        ))
    };
    assert_eq!(
        after("margin-top:10px", "margin-top:50px"),
        [(1, 0.0, 55.0)]
    );
    // The margin on the far side of the empty child collapses in as well.
    assert_eq!(
        after("margin:10px 0 40px", "margin-top:20px"),
        [(1, 0.0, 45.0)]
    );
    // A negative margin is added to the largest positive one.
    assert_eq!(
        after("margin-top:-10px", "margin-top:50px"),
        [(1, 0.0, 45.0)]
    );
    // Through several empty children.
    let chain = lines(&format!(
        "{BREAK}<div><div style='height:0;margin-top:10px'></div>\
         <div style='height:0;margin:20px 0 15px'></div>\
         <div style='height:20px;margin-top:5px'>X</div></div>"
    ));
    assert_eq!(chain, [(1, 0.0, 25.0)]);
    // And through two levels of parents.
    let deep = lines(&format!(
        "{BREAK}<div><div><div style='height:0;margin-top:10px'></div>\
         <div style='height:20px;margin-top:50px'>X</div></div></div>"
    ));
    assert_eq!(deep, [(1, 0.0, 55.0)]);
}

#[test]
fn the_margins_of_the_boxes_inside_an_empty_first_child_join_in_too() {
    // The empty child holds an empty box, and every margin of the two of
    // them meets the margin of the box after them.
    let inside = |inner: &str| {
        lines(&format!(
            "{BREAK}<div><div style='margin-top:10px'>\
             <div style='{inner}'></div></div>\
             <div style='height:20px;margin-top:50px'>X</div></div>"
        ))
    };
    assert_eq!(inside("margin-top:30px"), [(1, 0.0, 55.0)]);
    assert_eq!(inside("margin-top:70px"), [(1, 0.0, 75.0)]);
    // The block-end margin of the inner box collapses through it as well.
    assert_eq!(inside("margin-bottom:60px"), [(1, 0.0, 65.0)]);
    assert_eq!(inside("margin-top:-30px"), [(1, 0.0, 25.0)]);
    // Padding on the inner box keeps the empty child from collapsing
    // through, so the margin after it sits below.
    let padded = lines(&format!(
        "{BREAK}<div><div style='margin-top:10px'>\
         <div style='margin-top:20px;padding-top:1px'></div></div>\
         <div style='height:20px;margin-top:40px'>X</div></div>"
    ));
    assert_eq!(padded, [(1, 0.0, 66.0)]);
}

#[test]
fn the_margins_after_a_child_that_does_not_collapse_through_stay_inside() {
    // The padding keeps the child from being empty, so the margin of the box
    // after it sits below it.
    let padded = lines(&format!(
        "{BREAK}<div><div style='height:0;padding-top:1px;margin-top:10px'></div>\
         <div style='height:20px;margin-top:50px'>X</div></div>"
    ));
    assert_eq!(padded, [(1, 0.0, 66.0)]);
    // Text after the empty child is a line of the parent, with no margin of
    // its own.
    let text = lines(&format!(
        "{BREAK}<div><div style='height:0;margin-top:10px'></div>X</div>"
    ));
    assert_eq!(text, [(1, 0.0, 15.0)]);
}

#[test]
fn the_margin_of_a_first_child_offset_by_position_relative_stays_above_the_box() {
    // A relative offset moves the child without moving its margin, which
    // still collapses through the box to sit above it at the top of the page.
    assert_eq!(
        wrapped("", "position:relative;top:3px;margin-top:30px"),
        [(1, 0.0, 38.0), (1, 0.0, 68.0)]
    );
    assert_eq!(
        wrapped(
            "margin-top:20px",
            "position:relative;top:10px;margin-top:30px"
        ),
        [(1, 0.0, 45.0), (1, 0.0, 75.0)]
    );
    assert_eq!(
        wrapped("", "position:relative;top:-3px;margin-top:10px"),
        [(1, 0.0, 12.0), (1, 0.0, 42.0)]
    );
}

#[test]
fn the_flow_after_a_box_pulled_back_over_a_forced_break_follows_the_box() {
    // A negative margin pulls the box above the top of the page the break
    // opens, and the block after the box follows it there, whether the
    // margin is the box's own or that of its first child.
    for body in [
        format!("{BREAK}<div style='margin-top:-10px'>XX</div><div>ZZ</div>"),
        format!("{BREAK}<div><div style='margin-top:-10px'>XX</div></div><div>ZZ</div>"),
    ] {
        assert_eq!(lines(&body), [(1, 0.0, -5.0), (1, 0.0, 25.0)], "{body}");
    }
    // The boxes after it in its parent follow it too, and so does the flow
    // after the parent.
    let nested = lines(
        "<div><div style='height:30px'>a</div>\
         <div style='break-before:page;margin-top:-10px;height:30px'>XX</div>\
         <div>YY</div></div><div>ZZ</div>",
    );
    assert_eq!(nested, [(1, 0.0, -5.0), (1, 0.0, 25.0), (1, 0.0, 55.0)]);
    // A margin that pulls the box back over all of the content before the
    // break leaves that content on its page, and the break still opens the
    // next one, where the flow after the box goes on.
    let pulled_over = lines(
        "<div style='height:30px'>a</div>\
         <div style='break-before:page;margin-top:-30px'>XX</div><div>ZZ</div>",
    );
    assert_eq!(pulled_over, [(0, 0.0, 75.0), (1, 0.0, 5.0)]);
}

#[test]
fn a_forced_break_after_a_box_that_runs_past_a_page_edge_opens_the_page_after() {
    // The break sits at the top of the box's margin box. A negative margin
    // puts the border box above it, but the break still follows the content
    // that runs on to the second page, and opens the third.
    let tall = "<div style='height:110px'>a</div>";
    for (style, expected) in [
        ("margin-top:-10px", [(2, 0.0, -5.0), (2, 0.0, 25.0)]),
        (
            "position:relative;top:10px;margin-top:-10px",
            [(2, 0.0, 5.0), (2, 0.0, 25.0)],
        ),
        // A relative offset does not move the break either.
        (
            "position:relative;top:-10px",
            [(2, 0.0, -5.0), (2, 0.0, 35.0)],
        ),
    ] {
        let body = format!(
            "{tall}<div style='break-before:page;{style};height:30px'>XX</div><div>ZZ</div>"
        );
        assert_eq!(lines(&body), expected, "{body}");
    }
}

#[test]
fn a_forced_break_after_content_that_ends_at_a_page_edge_opens_the_page_there() {
    // The content reaches no further than the second page, and the break at
    // its end opens the third, above which a negative margin pulls the box.
    let body = "<div style='height:200px'>a</div>\
                <div style='break-before:page;margin-top:-10px;height:30px'>XX</div><div>ZZ</div>";
    assert_eq!(lines(body), [(2, 0.0, -5.0), (2, 0.0, 25.0)]);
}
