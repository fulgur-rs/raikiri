//! A scroll container in the columns of a multicol container laid out for
//! print: Chromium prints it cut at the column end, like a box that does not
//! scroll, where it shows it whole in one column on screen (see
//! `multicol_scroll_container`). The geometry below is what Chromium prints
//! for the same documents.

use raikiri_html::{
    FragmentKind, LayoutOptions, LayoutStatus, RenderResources, layout, parse_html_with_resources,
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

/// What the layout of `body` for `media` places: for each fragment of an
/// element with an id, the id, its `(x, y, width, height)` and the rect it
/// clips what it holds to, if any; and for each line of text, `"line"` and
/// its rect.
#[allow(clippy::type_complexity)]
fn placed(
    body: &str,
    media: MediaType,
) -> Vec<(String, (f32, f32, f32, f32), Option<(f32, f32, f32, f32)>)> {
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
        .filter_map(|fragment| {
            let name = match fragment.kind() {
                FragmentKind::Text => "line".to_owned(),
                _ => dom.attr(fragment.node(), "id")?.to_owned(),
            };
            let rect = fragment.rect();
            let clip = fragment
                .overflow_clip()
                .map(|clip| (clip.rect.x, clip.rect.y, clip.rect.width, clip.rect.height));
            Some((name, (rect.x, rect.y, rect.width, rect.height), clip))
        })
        .collect()
}

/// Six 20px lines, in two 100px columns filled in turn, below a 30px box:
/// three fit in the first column.
fn lines_in_columns(scroller_style: &str, wrapped: bool) -> String {
    let lines = "a<br>a<br>a<br>a<br>a<br>a";
    let content = if wrapped {
        format!("<div id=t>{lines}</div>")
    } else {
        lines.to_owned()
    };
    format!(
        "<div style='columns: 2; width: 200px; height: 100px; column-gap: 0; \
         column-fill: auto; font: 16px/20px monospace'><div style='height: 30px'></div>\
         <div id=s style='{scroller_style}'>{content}</div></div>"
    )
}

/// The pieces of `#s` among `placed`, with the rects they clip to.
fn pieces_of(
    placed: &[(String, (f32, f32, f32, f32), Option<(f32, f32, f32, f32)>)],
    id: &str,
) -> Vec<((f32, f32, f32, f32), Option<(f32, f32, f32, f32)>)> {
    placed
        .iter()
        .filter(|(name, _, _)| name == id)
        .map(|&(_, rect, clip)| (rect, clip))
        .collect()
}

/// The lines among `placed`.
fn lines_of(
    placed: &[(String, (f32, f32, f32, f32), Option<(f32, f32, f32, f32)>)],
) -> Vec<(f32, f32)> {
    placed
        .iter()
        .filter(|(name, _, _)| name == "line")
        .map(|&(_, (x, y, _, _), _)| (x, y))
        .collect()
}

/// A printed scroll container that holds lines of text is cut at the column
/// end like a box that does not clip: the lines that do not fit go on at the
/// top of the next column, and each piece clips them, so the last 10px piece
/// shows only the top of the fourth line (Chromium prints it so). On screen
/// it moves on whole.
#[test]
fn a_printed_scroll_container_breaks_between_its_lines() {
    let cut = [(0.0, 30.0, 100.0, 70.0), (100.0, 0.0, 100.0, 10.0)];
    let first_lines = [(0.0, 30.0), (0.0, 50.0), (0.0, 70.0)];
    let next_lines = [(100.0, 0.0), (100.0, 20.0), (100.0, 40.0)];
    for wrapped in [true, false] {
        for style in [
            "overflow: hidden; height: 80px",
            "overflow: auto; height: 80px",
            "overflow: hidden; max-height: 80px",
        ] {
            let found = placed(&lines_in_columns(style, wrapped), MediaType::Print);
            assert_eq!(
                pieces_of(&found, "s"),
                cut.map(|rect| (rect, Some(rect))),
                "{style} {wrapped}"
            );
            assert_eq!(
                lines_of(&found),
                [first_lines, next_lines].concat(),
                "{style} {wrapped}"
            );
            if wrapped {
                assert_eq!(
                    pieces_of(&found, "t"),
                    [
                        ((0.0, 30.0, 100.0, 70.0), None),
                        ((100.0, 0.0, 100.0, 60.0), None)
                    ],
                    "{style}"
                );
            }
            let shown = placed(&lines_in_columns(style, wrapped), MediaType::Screen);
            let whole = (100.0, 0.0, 100.0, 80.0);
            assert_eq!(
                pieces_of(&shown, "s"),
                [(whole, Some(whole))],
                "{style} {wrapped}"
            );
        }
    }
}

/// A box that `overflow: clip` clips holds lines of text: the columns break
/// it between them on screen too, where they used to leave the container a
/// single column as wide as itself.
#[test]
fn a_box_that_clips_its_lines_breaks_between_them_on_screen_too() {
    let cut = [(0.0, 30.0, 100.0, 70.0), (100.0, 0.0, 100.0, 10.0)];
    for wrapped in [true, false] {
        for media in [MediaType::Print, MediaType::Screen] {
            let found = placed(
                &lines_in_columns("overflow: clip; height: 80px", wrapped),
                media,
            );
            assert_eq!(
                pieces_of(&found, "s"),
                cut.map(|rect| (rect, Some(rect))),
                "{media:?} {wrapped}"
            );
        }
    }
}

/// A box with a height or a maximum height whose own lines overflow it is
/// cut at the column end, and the lines past the cut go on at the top of the
/// next column, past its last piece, as Chromium shows and prints them. It
/// used to move whole to the next column and grow to hold them.
#[test]
fn a_box_whose_lines_overflow_its_height_breaks_between_them() {
    for (style, media) in [
        ("height: 80px", MediaType::Print),
        ("height: 80px", MediaType::Screen),
        ("max-height: 80px", MediaType::Print),
        ("max-height: 80px", MediaType::Screen),
    ] {
        let found = placed(&lines_in_columns(style, false), media);
        assert_eq!(
            pieces_of(&found, "s"),
            [
                ((0.0, 30.0, 100.0, 70.0), None),
                ((100.0, 0.0, 100.0, 10.0), None)
            ],
            "{style} {media:?}"
        );
        assert_eq!(
            lines_of(&found),
            [
                (0.0, 30.0),
                (0.0, 50.0),
                (0.0, 70.0),
                (100.0, 0.0),
                (100.0, 20.0),
                (100.0, 40.0)
            ],
            "{style} {media:?}"
        );
    }
}
