//! `::first-line` values that size the first line's boxes: `em` edges of the
//! inline boxes on it, and the line of a block-level `::before` that holds it.
//! The expected positions are Chromium's.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));

/// The text, font size and origin of each run on the first page of `body`.
fn runs(body: &str) -> Vec<(String, f32, (f32, f32))> {
    let html = format!(
        "<!doctype html><style>
          @page {{ size: 300px 200px; margin: 0 }}
          body {{ margin: 0; font: 10px/10px Ahem }}
          p {{ margin: 0; width: max-content; text-align: right }}
          p::first-line {{ font-size: 20px; line-height: 20px }}
          .e {{ margin-left: 1em; border-left: 0.5em solid green; padding-left: 1em }}
          #q::before, #m::before {{ content: \"XXX\"; display: block }}
          #m, #n {{ display: list-item; list-style: inside square }}
          #n::before {{ content: \"XXX\"; display: block }}
          #n::marker {{ content: none }}
          .k {{ margin-left: max(5px, 2px) }}
          #g::before {{ content: \"X\"; padding-left: 1em }}
        </style>{body}"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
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
    let page = result.pages().next().expect("one page");
    page.text_runs()
        .iter()
        .map(|run| (run.text.to_owned(), run.font_size, run.origin))
        .collect()
}

fn x_of(runs: &[(String, f32, (f32, f32))], text: &str) -> f32 {
    runs.iter()
        .find(|(t, ..)| t == text)
        .unwrap_or_else(|| panic!("no run {text:?} in {runs:?}"))
        .2
        .0
}

#[test]
fn em_edges_of_first_line_boxes_follow_the_first_line_font() {
    let runs = runs(
        r#"<p><span class="e">A</span><span>B</span><br><span class="e">C</span><span>D</span></p>"#,
    );
    // The first line's edges are 1em, 0.5em and 1em of 20px; the second
    // line's of 10px. The max-content width is the first line's 90px, and
    // the second line is right-aligned in it.
    assert_eq!(x_of(&runs, "A"), 50.0, "{runs:?}");
    assert_eq!(x_of(&runs, "B"), 70.0, "{runs:?}");
    assert_eq!(x_of(&runs, "C"), 70.0, "{runs:?}");
    assert_eq!(x_of(&runs, "D"), 80.0, "{runs:?}");
}

#[test]
fn the_line_of_a_leading_block_before_takes_the_first_line_font() {
    let runs = runs(r#"<p id="q">body</p>"#);
    let before = runs.iter().find(|(t, ..)| t == "XXX").expect("before run");
    let body = runs.iter().find(|(t, ..)| t == "body").expect("body run");
    assert_eq!(before.1, 20.0, "{runs:?}");
    assert_eq!(body.1, 10.0, "{runs:?}");
    // The 20px-high first line, then the body's 10px line; the max-content
    // width is the first line's 60px.
    assert_eq!(before.2, (0.0, 16.0), "{runs:?}");
    assert_eq!(body.2, (20.0, 28.0), "{runs:?}");
}

#[test]
fn edges_with_comparison_functions_apply_on_the_first_line() {
    let runs = runs(r#"<p><span class="k">A</span>B</p>"#);
    assert_eq!(x_of(&runs, "A"), 5.0, "{runs:?}");
    assert_eq!(x_of(&runs, "B"), 25.0, "{runs:?}");
}

#[test]
fn an_inside_marker_keeps_the_first_line_from_a_block_before() {
    // The marker's line is the first formatted line, so the block `::before`
    // after it is on a later line.
    let runs = runs(r#"<p id="m">body</p>"#);
    let before = runs.iter().find(|(t, ..)| t == "XXX").expect("before run");
    assert_eq!(before.1, 10.0, "{runs:?}");
    // Below the marker's 20px line.
    assert_eq!(before.2.1, 28.0, "{runs:?}");
}

#[test]
fn em_edges_of_an_inline_before_follow_the_first_line_font() {
    let runs = runs(r#"<p id="g"><span>B</span></p>"#);
    assert_eq!(x_of(&runs, "X"), 20.0, "{runs:?}");
    assert_eq!(x_of(&runs, "B"), 40.0, "{runs:?}");
}

#[test]
fn a_suppressed_marker_leaves_the_first_line_to_a_block_before() {
    let runs = runs(r#"<p id="n">body</p>"#);
    let before = runs.iter().find(|(t, ..)| t == "XXX").expect("before run");
    assert_eq!(before.1, 20.0, "{runs:?}");
}
