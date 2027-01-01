//! Which lines take the `text-box-trim` of a block container (CSS Inline 3
//! §4.1): its first and last formatted lines, wherever they are among its
//! descendants. The expected positions are the ones Chromium computes for
//! the same markup with `10px/30px Ahem` text, so a trimmed side takes 10px
//! off the box.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// The top of the `<i id=after>` that follows `body`, which is the height of
/// what `body` lays out.
fn height_of(body: &str) -> f32 {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         html, body {{ margin: 0 }} body {{ font: 10px/30px Ahem }} p {{ margin: 0 }} \
         i {{ display: block; height: 10px }}</style>{body}<i id=after></i>"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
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
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    page.fragments()
        .find(|fragment| dom.attr(fragment.node(), "id") == Some("after"))
        .expect("the box after")
        .rect()
        .y
}

#[test]
fn an_empty_block_after_the_last_line_keeps_it_untrimmed() {
    assert_eq!(
        height_of("<div style='text-box-trim: trim-end'><p>X</p><div></div></div>"),
        30.0
    );
    assert_eq!(
        height_of("<div style='text-box-trim: trim-end'><p>X</p></div>"),
        20.0
    );
}

#[test]
fn an_inside_marker_line_is_the_first_formatted_line() {
    let list = |item: &str| {
        format!(
            "<ul style='text-box-trim: trim-start; list-style-position: inside; \
             margin: 0; padding: 0'><li {item}><p>X</p></li></ul>"
        )
    };
    // The marker's line is trimmed instead of the paragraph's.
    assert_eq!(height_of(&list("")), 50.0);
    // With no marker the paragraph's line is the first.
    assert_eq!(height_of(&list("style='list-style: none'")), 20.0);
    // Content of its own makes a line even with no list style.
    assert_eq!(
        height_of(&format!(
            "<style>.m::marker {{ content: 'X' }}</style>{}",
            list("class=m style='list-style-type: none'")
        )),
        50.0
    );
}

#[test]
fn a_block_before_pseudo_element_holds_the_first_formatted_line() {
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block }</style>\
             <div class=g style='text-box-trim: trim-start'><p>X</p></div>"
        ),
        50.0
    );
    // Padding on the box's block-start stops the trim, as for a block child,
    // and the box's own trim still applies.
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block; padding-top: 1px }</style>\
             <div class=g style='text-box-trim: trim-start'><p>X</p></div>"
        ),
        61.0
    );
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block; padding-top: 1px; \
             text-box-trim: trim-start }</style>\
             <div class=g style='text-box-trim: trim-start'><p>X</p></div>"
        ),
        51.0
    );
    // A block `::before` or `::after` that is all the element holds has both
    // its first and its last formatted line.
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block }</style>\
             <div class=g style='text-box-trim: trim-both'></div>"
        ),
        10.0
    );
    assert_eq!(
        height_of(
            "<style>.g::after { content: 'X'; display: block }</style>\
             <div class=g style='text-box-trim: trim-both'></div>"
        ),
        10.0
    );
    // The box's own trim of its end applies to its last line, though more
    // of the paragraph follows it.
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block; text-box-trim: trim-end }</style>\
             <div class=g></div>"
        ),
        20.0
    );
    assert_eq!(
        height_of(
            "<style>.g::after { content: 'X'; display: block; text-box-trim: trim-end }</style>\
             <div class=g>Y</div>"
        ),
        50.0
    );
    // An inside marker's line comes before a block `::before`, so only the
    // marker's line is trimmed.
    assert_eq!(
        height_of(
            "<style>li::before { content: 'X'; display: block }</style>\
             <ul style='margin: 0; padding: 0'>\
             <li style='list-style-position: inside; text-box-trim: trim-start'></li></ul>"
        ),
        50.0
    );
    // An element with no box trims nothing of its own.
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block }</style>\
             <div class=g style='display: contents; text-box-trim: trim-both'></div>"
        ),
        30.0
    );
    // Content of the element after the `::before` keeps its end.
    assert_eq!(
        height_of(
            "<style>.g::before { content: 'X'; display: block }</style>\
             <div class=g style='text-box-trim: trim-both'><p>X</p></div>"
        ),
        40.0
    );
    // Likewise a border on the block-end of a block `::after`.
    assert_eq!(
        height_of(
            "<style>.g::after { content: 'X'; display: block; border-bottom: 1px solid }</style>\
             <div class=g style='text-box-trim: trim-end'><p>X</p></div>"
        ),
        61.0
    );
}

#[test]
fn display_contents_and_inline_boxes_pass_the_trim_through() {
    assert_eq!(
        height_of(
            "<div style='text-box-trim: trim-both'>\
             <section style='display: contents'><p>X</p></section></div>"
        ),
        10.0
    );
    assert_eq!(
        height_of("<div style='text-box-trim: trim-both'><span><div>X</div></span></div>"),
        10.0
    );
    // A comment makes no line either.
    assert_eq!(
        height_of("<div style='text-box-trim: trim-end'><p>X</p><!-- note --></div>"),
        20.0
    );
    // An empty `display: contents` element makes no line.
    assert_eq!(
        height_of(
            "<div style='text-box-trim: trim-end'><p>X</p>\
             <x style='display: contents'></x></div>"
        ),
        20.0
    );
}

#[test]
fn a_floated_first_letter_keeps_its_own_trim() {
    // The paragraph beside the drop cap is trimmed to Ahem's cap height and
    // baseline: 8px.
    assert_eq!(
        height_of(
            "<style>.fl::first-letter { float: left; font-size: 30px; line-height: 60px }</style>\
             <article style='text-box: trim-both cap alphabetic'><p class=fl>Lorem ipsum</p></article>"
        ),
        8.0
    );
}
