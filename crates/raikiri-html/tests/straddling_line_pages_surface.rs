//! A line that crosses the edge between two pages is listed on both, as
//! Chromium prints it cut at the edge on each, and its text belongs to the
//! page holding its baseline. Pages are 100px square without margins, with
//! Ahem glyphs of 20px on lines of 30px.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, PaintEvent,
    RenderResources, layout, parse_html_with_resources,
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

/// A run as its text, the top of its glyphs on the page and whether the page
/// carries its text.
type Run = (String, i32, bool);

/// Each page's runs, then the number of text line events in the page's paint
/// order.
fn page_runs(body: &str) -> Vec<(Vec<Run>, usize)> {
    let result = lay_out(body);
    (0..result.page_count())
        .map(|index| {
            let page = result.page(index).unwrap();
            let runs = page.text_runs();
            let lines = page
                .paint_order_for_text_runs(&runs)
                .iter()
                .filter(|event| matches!(event, PaintEvent::TextLine(_)))
                .count();
            let runs = runs
                .iter()
                .map(|run| {
                    let top = (run.origin.1 - run.ascent).round() as i32;
                    (run.text.trim().to_owned(), top, run.owns_text)
                })
                .collect();
            (runs, lines)
        })
        .collect()
}

#[test]
fn a_line_pulled_back_over_a_forced_break_is_on_both_pages_with_its_text_after_it() {
    // The negative margin pulls `Z` (glyphs 85px to 105px in the flow) back
    // over the break: Chromium paints it at the end of the first page and at
    // the start of the second, and its baseline at 101px puts its text on
    // the second.
    let negative_margin = "<div style='height:30px'>A</div>\
         <div style='height:20px;margin-bottom:5px;break-after:page'>T</div>\
         <div style='height:0;margin-bottom:-20px'></div><div>Z</div>";
    let pages = page_runs(negative_margin);
    assert_eq!(pages.len(), 2);
    assert_eq!(
        pages[0],
        (
            vec![
                ("A".into(), 5, true),
                ("T".into(), 35, true),
                ("Z".into(), 85, false)
            ],
            3
        )
    );
    assert_eq!(pages[1], (vec![("Z".into(), -15, true)], 1));

    // A negative top margin after a forced break does the same.
    let pages = page_runs(
        "<div style='height:30px'>a</div><div style='break-before:page;margin-top:-20px'>XX</div>",
    );
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].0[1], ("XX".into(), 85, false));
    assert_eq!(pages[1], (vec![("XX".into(), -15, true)], 1));
}

#[test]
fn a_line_taller_than_the_page_keeps_its_text_on_the_page_of_its_baseline() {
    // The 150px line puts its baseline at 81px, on the first page, and
    // reaches 50px into the second.
    let pages = page_runs("<div style='line-height:150px'>T</div><div>a</div>");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0], (vec![("T".into(), 65, true)], 1));
    assert_eq!(
        pages[1],
        (vec![("T".into(), -35, false), ("a".into(), 55, true)], 2)
    );
}

#[test]
fn lines_inside_their_pages_carry_their_text_once() {
    let pages = page_runs("<div style='width:20px'>a b c d e f g</div>");
    assert_eq!(pages.len(), 3);
    let owned: Vec<String> = pages
        .iter()
        .flat_map(|(runs, _)| runs.iter().filter(|run| run.2).map(|run| run.0.clone()))
        .collect();
    assert_eq!(owned, ["a", "b", "c", "d", "e", "f", "g"]);
    assert!(pages.iter().flat_map(|(runs, _)| runs).all(|run| run.2));
}
