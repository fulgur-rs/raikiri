//! A scroll container in the columns of a multicol container laid out for
//! print: Chromium prints it cut at the column end, like a box that does not
//! scroll, where it shows it whole in one column on screen (see
//! `multicol_scroll_container`). The geometry below is what Chromium prints
//! for the same documents.

use raikiri_html::{
    LayoutOptions, LayoutStatus, RenderResources, layout, parse_html_with_resources,
};
use raikiri_style::MediaType;
use raikiri_traits::{LayoutConfig, PageDefaults};

/// A two-column container, 100px wide columns, filled in turn, 100px high,
/// that starts with a 30px box.
fn columns(scroller: &str) -> String {
    format!(
        "<div style='columns: 2; width: 200px; height: 100px; column-gap: 0; \
         column-fill: auto'><div style='height: 30px'></div>{scroller}</div>"
    )
}

/// The `(x, y, width, height)` that each fragment of `#s` shows in the
/// layout of `body` for `media`. A piece cut from the whole box reaches from
/// its top to the end of the box, and its column, 100px tall, clips it.
fn rects(body: &str, media: MediaType) -> Vec<(f32, f32, f32, f32)> {
    clipped_rects(body, media, 100.0)
}

/// [`rects`] for columns `column_height` tall.
fn clipped_rects(body: &str, media: MediaType, column_height: f32) -> Vec<(f32, f32, f32, f32)> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0 }}</style>{body}"
    );
    let resources = RenderResources::new();
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::builder().fragmentation_media(media).build(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    let page = result.page(0).expect("one page");
    let dom = page.dom();
    page.fragments()
        .filter(|fragment| dom.attr(fragment.node(), "id") == Some("s"))
        .map(|fragment| {
            let rect = fragment.rect();
            (
                rect.x,
                rect.y,
                rect.width,
                rect.height.min(column_height - rect.y),
            )
        })
        .collect()
}

/// An 80px scroll container below a 30px box: printed, the column end cuts
/// it after 70px and its last 10px start the next column, for every value
/// of `overflow` that scrolls and for a maximum height as for a height.
#[test]
fn a_printed_scroll_container_is_cut_at_the_column_end() {
    let content = "<div style='height: 300px'></div>";
    for style in [
        "overflow: hidden; height: 80px",
        "overflow: auto; height: 80px",
        "overflow: scroll; height: 80px",
        "overflow: hidden; max-height: 80px",
    ] {
        let body = columns(&format!("<div id=s style='{style}'>{content}</div>"));
        assert_eq!(
            rects(&body, MediaType::Print),
            [(0.0, 30.0, 100.0, 70.0), (100.0, 0.0, 100.0, 10.0)],
            "{style}"
        );
        // On screen the column end does not cut it, so it moves on whole.
        assert_eq!(
            rects(&body, MediaType::Screen),
            [(100.0, 0.0, 100.0, 80.0)],
            "{style}"
        );
    }
}

/// A scroll container with no height of its own is cut the same way when
/// printed, and moves on whole on screen, as Chromium shows it.
#[test]
fn a_scroll_container_with_no_height_moves_whole_only_on_screen() {
    let body = columns(
        "<div id=s style='overflow: hidden'><div style='height: 70px'></div>\
         <div style='height: 10px'></div></div>",
    );
    assert_eq!(
        rects(&body, MediaType::Print),
        [(0.0, 30.0, 100.0, 70.0), (100.0, 0.0, 100.0, 10.0)]
    );
    assert_eq!(rects(&body, MediaType::Screen), [(100.0, 0.0, 100.0, 80.0)]);
    let minimum = columns(
        "<div id=s style='overflow: hidden; min-height: 80px'>\
         <div style='height: 20px'></div></div>",
    );
    assert_eq!(
        rects(&minimum, MediaType::Screen),
        [(100.0, 0.0, 100.0, 80.0)]
    );
}

/// A box that `overflow: clip` clips is no scroll container, so a column end
/// cuts it on screen as well as in print, as Chromium does.
#[test]
fn a_box_that_clips_is_cut_at_the_column_end_on_screen_too() {
    let body = columns(
        "<div id=s style='overflow: clip; height: 80px'>\
         <div style='height: 300px'></div></div>",
    );
    for media in [MediaType::Print, MediaType::Screen] {
        assert_eq!(
            rects(&body, media),
            [(0.0, 30.0, 100.0, 70.0), (100.0, 0.0, 100.0, 10.0)],
            "{media:?}"
        );
    }
}

/// A printed scroll container that only a maximum height bounds is cut at
/// the column end at the height the maximum gives it.
#[test]
fn a_printed_scroll_container_bounded_by_a_maximum_is_cut_at_its_height() {
    let body = "<div style='columns: 2; width: 200px; height: 100px; column-gap: 0; \
                column-fill: auto'><div id=s style='overflow: hidden; max-height: 150px'>\
                <div style='height: 500px'></div></div></div>";
    assert_eq!(
        rects(body, MediaType::Print),
        [(0.0, 0.0, 100.0, 100.0), (100.0, 0.0, 100.0, 50.0)]
    );
}

/// Balanced columns of a printed scroll container hold what it shows, not
/// what it clips: an 80px box clipping a 300px one balances to two 40px
/// columns, and after a 30px box to two 55px ones, as Chromium prints them.
#[test]
fn a_printed_scroll_container_balances_columns_by_what_it_shows() {
    let scroller = "<div id=s style='overflow: hidden; height: 80px'>\
                    <div style='height: 300px'></div></div>";
    let balanced = |before: &str| {
        format!("<div style='columns: 2; width: 200px; column-gap: 0'>{before}{scroller}</div>")
    };
    assert_eq!(
        clipped_rects(&balanced(""), MediaType::Print, 40.0),
        [(0.0, 0.0, 100.0, 40.0), (100.0, 0.0, 100.0, 40.0)]
    );
    assert_eq!(
        clipped_rects(
            &balanced("<div style='height: 30px'></div>"),
            MediaType::Print,
            55.0
        ),
        [(0.0, 30.0, 100.0, 25.0), (100.0, 0.0, 100.0, 55.0)]
    );
}
