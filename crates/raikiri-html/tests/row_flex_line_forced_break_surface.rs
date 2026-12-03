//! A break forced before an item on the first line of a row flex container
//! falls before the container, and a break forced after an item, or after a
//! box inside one, falls before the border box of the first item of the next
//! line. The padding and border above the line go to the next page with it.
//! Where each glyph falls is what Chromium prints for the same documents on
//! pages 100px tall, with Ahem lines of 20px and a line height of 30px.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(body: &str) -> DocumentLayout {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:100px 100px;margin:0}} body{{margin:0;font:20px/30px Ahem}}</style><body>{body}</body>"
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
    result
}

/// The page, glyph and glyph top of every glyph of `body`, and the number of
/// pages.
fn glyph_tops(body: &str) -> (Vec<Glyph>, u32) {
    let result = lay_out(body);
    let mut tops = Vec::new();
    for index in 0..result.page_count() {
        let page = result.page(index).unwrap();
        for run in page.text_runs() {
            let top = (run.origin.1 - run.ascent).round() as i32;
            for glyph in run.text.chars().filter(|glyph| !glyph.is_whitespace()) {
                tops.push((index, glyph, top));
            }
        }
    }
    tops.sort_unstable();
    (tops, result.page_count())
}

/// The pages that hold a fragment of the box with the id `c`.
fn box_pages(body: &str) -> Vec<u32> {
    let result = lay_out(body);
    (0..result.page_count())
        .filter(|&index| {
            let page = result.page(index).unwrap();
            let dom = page.dom();
            page.fragments()
                .any(|fragment| dom.attr(fragment.node(), "id") == Some("c"))
        })
        .collect()
}

const BORDER: &str = "border-top:10px solid";

/// A page, a glyph on it, and the top of the glyph.
type Glyph = (u32, char, i32);

#[test]
fn a_break_forced_before_an_item_of_the_first_line_falls_before_the_container() {
    // The first or a later item of a single line, an item of the first of
    // several lines, and the first item of a nested container that begins
    // the item of the outer one: the line starts the next page below the
    // border of each container around it.
    let rows: [(String, &[Glyph]); 4] = [
        (
            format!(
                "<div>A</div><div style='display:flex;{BORDER}'><div style='break-before:page;width:40px'>D</div><div>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15)],
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;{BORDER}'><div style='width:40px'>D</div><div style='break-before:page'>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15)],
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;flex-wrap:wrap;{BORDER}'><div style='width:50%'>D</div><div style='width:50%;break-before:page'>E</div><div style='width:50%'>G</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15), (1, 'G', 45)],
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;flex-wrap:wrap;{BORDER}'><div style='width:100%;display:flex;flex-wrap:wrap;{BORDER}'><div style='width:50%;break-before:page'>D</div><div style='width:50%'>E</div></div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 25), (1, 'E', 25)],
        ),
    ];
    for (body, expected) in rows {
        assert_eq!(glyph_tops(&body), (expected.to_vec(), 2), "{body}");
    }
}

#[test]
fn a_break_forced_before_an_item_of_a_later_line_stays_inside_the_container() {
    let body = format!(
        "<div>A</div><div style='display:flex;flex-wrap:wrap;{BORDER}'><div style='width:50%'>D</div><div style='width:50%'>E</div><div style='width:50%;break-before:page'>G</div></div>"
    );
    assert_eq!(
        glyph_tops(&body),
        (
            vec![(0, 'A', 5), (0, 'D', 45), (0, 'E', 45), (1, 'G', 5)],
            2
        )
    );
}

#[test]
fn a_break_the_container_already_starts_a_page_for_opens_no_other() {
    // The container starts the document, or a page that a break before it,
    // or after the box before it, opens: the break before its item is the
    // same break.
    let rows: [(String, &[Glyph], u32); 3] = [
        (
            "<div style='display:flex;flex-wrap:wrap'><div style='width:50%;break-before:page'>D</div></div><div>Z</div>".to_string(),
            &[(0, 'D', 5), (0, 'Z', 35)],
            1,
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;break-before:page;{BORDER}'><div style='width:40px'>D</div><div style='break-before:page'>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15)],
            2,
        ),
        (
            format!(
                "<div style='break-after:page'>A</div><div style='display:flex;flex-wrap:wrap;{BORDER}'><div style='width:50%;break-before:page'>D</div><div style='width:50%'>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15)],
            2,
        ),
    ];
    for (body, expected, pages) in rows {
        assert_eq!(glyph_tops(&body), (expected.to_vec(), pages), "{body}");
    }
}

#[test]
fn a_break_forced_after_a_line_moves_the_first_item_of_the_next_line_whole() {
    // After an item of the line, and after an item of a nested container
    // that is the line: the item that starts the next line starts the next
    // page with its border, and leaves nothing of itself on the first. A
    // break after the last box inside an item is the break after the item.
    let rows: [(String, &[Glyph]); 3] = [
        (
            format!(
                "<div style='display:flex;flex-wrap:wrap'><div style='width:100%;break-after:page'>D</div><div id=c style='width:100%;{BORDER}'>H</div></div>"
            ),
            &[(0, 'D', 5), (1, 'H', 15)],
        ),
        (
            format!(
                "<div style='display:flex;flex-wrap:wrap'><div style='width:100%'><div>D</div><div style='break-after:page'>E</div></div><div id=c style='width:100%;{BORDER}'>H</div></div>"
            ),
            &[(0, 'D', 5), (0, 'E', 35), (1, 'H', 15)],
        ),
        (
            format!(
                "<div style='display:flex;flex-wrap:wrap'><div style='width:100%;display:flex;flex-wrap:wrap'><div style='width:50%'>D</div><div style='width:50%;break-after:page'>E</div></div><div id=c style='width:100%;display:flex;flex-wrap:wrap;{BORDER}'><div style='width:50%'>H</div><div style='width:50%'>I</div></div></div>"
            ),
            &[(0, 'D', 5), (0, 'E', 5), (1, 'H', 15), (1, 'I', 15)],
        ),
    ];
    for (body, expected) in rows {
        assert_eq!(glyph_tops(&body), (expected.to_vec(), 2), "{body}");
        assert_eq!(box_pages(&body), vec![1], "{body}");
    }
}

#[test]
fn only_a_page_break_that_ends_a_line_falls_before_the_next() {
    // A column break after an item is no page break, and a page break after
    // a box in the middle of an item splits that item: the next line follows
    // the rest of the item on the page the break opens.
    let rows: [(String, &[Glyph]); 2] = [
        (
            format!(
                "<div style='break-after:page'>Q</div><div style='display:flex;flex-wrap:wrap'><div style='width:100%;break-after:column'>D</div><div id=c style='width:100%;{BORDER}'>H</div></div>"
            ),
            &[(0, 'Q', 5), (1, 'D', 5), (1, 'H', 45)],
        ),
        (
            format!(
                "<div style='display:flex;flex-wrap:wrap'><div style='width:100%'><div style='break-after:page'>D</div><div>E</div></div><div id=c style='width:100%;{BORDER}'>H</div></div>"
            ),
            &[(0, 'D', 5), (1, 'E', 5), (1, 'H', 45)],
        ),
    ];
    for (body, expected) in rows {
        assert_eq!(glyph_tops(&body), (expected.to_vec(), 2), "{body}");
        assert_eq!(box_pages(&body), vec![1], "{body}");
    }
}

#[test]
fn an_item_in_a_box_with_no_box_of_its_own_and_a_container_margin_break_alike() {
    // An item inside a `display: contents` element is an item of the line,
    // and the margin above the container goes with it to the next page, as
    // for a break before the first item.
    let rows: [(String, &[Glyph]); 3] = [
        (
            format!(
                "<div>A</div><div style='display:flex;{BORDER}'><div style='width:40px'>D</div><span style='display:contents'><div style='break-before:page'>E</div></span></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 15), (1, 'E', 15)],
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;margin-top:20px;{BORDER}'><div style='width:40px'>D</div><div style='break-before:page'>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 35), (1, 'E', 35)],
        ),
        (
            format!(
                "<div>A</div><div style='display:flex;margin-top:20px;{BORDER}'><div style='width:40px;break-before:page'>D</div><div>E</div></div>"
            ),
            &[(0, 'A', 5), (1, 'D', 35), (1, 'E', 35)],
        ),
    ];
    for (body, expected) in rows {
        assert_eq!(glyph_tops(&body), (expected.to_vec(), 2), "{body}");
    }
}
