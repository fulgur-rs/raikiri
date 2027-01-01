//! An initial letter (CSS Inline 3 §7) is a `::first-letter` sized to span
//! the lines it sinks into, from the cap height of the first to the
//! baseline of the last, and placed at the start of its paragraph as a
//! float that the lines flow around. The expected origins of the glyph runs
//! are where Chromium paints that text: the inline start of the run and its
//! baseline (Ahem's cap height and ascent are 0.8em), with no body margin
//! and `20px/24px Ahem` text.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// A face with only a few Latin capitals and no punctuation, whose cap
/// height is 0.75em.
const NO_PUNCTUATION: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/CanvasTest-nospace.ttf"
));

/// What the first page of an 800x600 document that holds `body` lays out:
/// the border boxes `[x, y, width, height]` of the elements with an `id`,
/// and the text of each glyph run with its origin.
type Laid = (Vec<(String, [f32; 4])>, Vec<(String, [f32; 2])>);

fn laid_out(body: &str) -> Laid {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 20px/24px Ahem }}</style>{body}"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .font_bytes("NoPunctuation", NO_PUNCTUATION.to_vec())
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
    let mut boxes: Vec<(String, [f32; 4])> = Vec::new();
    for fragment in page.fragments() {
        if let Some(id) = dom.attr(fragment.node(), "id")
            && !boxes.iter().any(|(seen, _)| seen == id)
        {
            let rect = fragment.rect();
            boxes.push((id.to_owned(), [rect.x, rect.y, rect.width, rect.height]));
        }
    }
    let runs = page
        .text_runs()
        .iter()
        .map(|run| (run.text.to_owned(), [run.origin.0, run.origin.1]))
        .collect();
    (boxes, runs)
}

/// The origins of the runs of `body` whose text is in `texts`.
fn origins(body: &str, texts: &[&str]) -> Vec<[f32; 2]> {
    let (_, runs) = laid_out(body);
    texts
        .iter()
        .map(|text| {
            runs.iter()
                .find(|(run, _)| run == text)
                .unwrap_or_else(|| panic!("no run {text:?} in {runs:?}"))
                .1
        })
        .collect()
}

#[test]
fn a_dropped_letter_spans_its_lines() {
    let body = "<style>p::first-letter { initial-letter: 3 drop; font-size: 100px; \
                line-height: 50px }</style><p style='margin: 0; width: 230px'>Abc<br>def<br>ghi<br>jkl<br>mno</p>";
    assert_eq!(
        origins(body, &["A", "bc", "def", "jkl", "mno"]),
        [
            [0.0, 66.0],
            [80.0, 18.0],
            [80.0, 42.0],
            [80.0, 90.0],
            [0.0, 114.0]
        ]
    );
}

#[test]
fn a_raised_letter_moves_the_lines_down_to_its_baseline() {
    let body = "<style>p::first-letter { initial-letter: 3 raise }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(
        origins(body, &["A", "bc", "def", "ghi"]),
        [[0.0, 66.0], [80.0, 66.0], [80.0, 90.0], [0.0, 114.0]]
    );
}

#[test]
fn a_sunk_letter_rises_by_the_lines_it_does_not_sink() {
    let body = "<style>p::first-letter { initial-letter: 3 2 }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi<br>jkl</p>";
    assert_eq!(
        origins(body, &["A", "bc", "def", "ghi"]),
        [[0.0, 66.0], [80.0, 42.0], [80.0, 66.0], [80.0, 90.0]]
    );
}

#[test]
fn the_letter_sinks_into_the_lines_of_its_paragraph() {
    // The `::first-letter` comes from the outer block, but the letter spans
    // the 24px lines of the paragraph that holds it.
    let body = "<style>div::first-letter { initial-letter: 3 }</style>\
                <div style='line-height: 30px'><p style='margin: 0; width: 230px; \
                line-height: 24px'>Abc<br>def<br>ghi<br>jkl</p></div>";
    assert_eq!(
        origins(body, &["A", "bc", "ghi", "jkl"]),
        [[0.0, 66.0], [80.0, 18.0], [80.0, 66.0], [80.0, 90.0]]
    );
}

#[test]
fn the_letter_spans_lines_of_any_line_height() {
    // `normal` lines of Ahem are 20px tall, its ascent and descent; `1.2`
    // lines are 24px.
    for (line_height, [letter, third]) in [("normal", [56.0, 56.0]), ("1.2", [66.0, 66.0])] {
        let body = format!(
            "<style>p::first-letter {{ initial-letter: 3 }}</style>\
             <p style='margin: 0; width: 230px; line-height: {line_height}'>Abc<br>def<br>ghi</p>"
        );
        let [a, ghi] = origins(&body, &["A", "ghi"])[..] else {
            unreachable!()
        };
        assert_eq!([a[1], ghi[1]], [letter, third], "{line_height}");
    }
}

#[test]
fn the_letter_box_ends_at_the_bottom_of_its_ink() {
    // Ahem's `É` has no ink below its baseline, so the letter's box ends on
    // the third baseline and the fourth line is clear of it.
    let body = "<style>p::first-letter { initial-letter: 3 }</style>\
                <p style='margin: 0; width: 230px'>Ébc<br>def<br>ghi<br>jkl</p>";
    assert_eq!(
        origins(body, &["É", "ghi", "jkl"]),
        [[0.0, 66.0], [80.0, 66.0], [0.0, 90.0]]
    );
}

#[test]
fn a_letter_that_sinks_more_lines_than_its_size_starts_at_the_first_line() {
    // `2 4` is two lines tall, its top on the first line's cap height.
    let body = "<style>p::first-letter { initial-letter: 2 4 }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(
        origins(body, &["A", "bc", "def"]),
        [[0.0, 42.0], [50.0, 18.0], [50.0, 42.0]]
    );
}

#[test]
fn the_letter_is_measured_as_text_transform_draws_it() {
    // Ahem's `É` has no ink below its baseline and `é` fills its em box, so
    // the fourth line clears the letter only when it is drawn as `É`.
    let fourth = |transform: &str, text: &str| {
        let body = format!(
            "<style>p::first-letter {{ initial-letter: 3; text-transform: {transform} }}</style>\
             <p style='margin: 0; width: 230px'>{text}bc<br>def<br>ghi<br>jkl</p>"
        );
        origins(&body, &["jkl"])[0]
    };
    assert_eq!(fourth("uppercase", "é"), [0.0, 90.0]);
    assert_eq!(fourth("lowercase", "É"), [80.0, 90.0]);
}

#[test]
fn the_letter_is_measured_with_its_font_variation_settings() {
    // Ahem has no axes, so the settings leave the letter as it is.
    let body = "<style>p::first-letter { initial-letter: 3; \
                font-variation-settings: 'wght' 700 }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 66.0], [80.0, 18.0]]);
}

#[test]
fn the_letter_border_and_padding_do_not_move_its_glyph() {
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                padding-top: max(10px, 1%); border-top: 5px solid }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi<br>jkl</p>";
    // As without them: `jkl` is still beside the letter's box.
    assert_eq!(
        origins(body, &["A", "bc", "jkl"]),
        [[0.0, 66.0], [80.0, 18.0], [80.0, 90.0]]
    );
    // A percentage that wins its comparison resolves against the
    // paragraph's width, 23px here, and still leaves the glyph in place,
    // as it does beside a comparison in the margin.
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                padding-top: max(10px, 10%) }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 66.0], [80.0, 18.0]]);
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                padding-top: max(10px, 10%); margin-top: max(10px, 1%) }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 76.0], [80.0, 18.0]]);
    // A comparison that comes out negative is no padding at all.
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                padding-top: min(-3px, 5%) }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 66.0], [80.0, 18.0]]);
    // So is a `calc()` that comes out negative.
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                padding-top: calc(10px - 10%) }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 66.0], [80.0, 18.0]]);
}

#[test]
fn the_letter_sits_at_the_line_start_of_its_paragraph() {
    // The letter inherits `rtl` from its span, but the start of the
    // paragraph's lines is on the left (CSS Inline 3 §7.6).
    let body = "<style>p::first-letter { initial-letter: 3 drop }</style>\
                <p style='margin: 0; width: 230px'><span dir=rtl>Abc</span><br>def</p>";
    assert_eq!(origins(body, &["A", "def"]), [[0.0, 66.0], [80.0, 42.0]]);
}

#[test]
fn the_letter_keeps_a_comparison_in_its_margin() {
    // `max(10px, 1%)` resolves to 10px against the 230px paragraph and
    // moves the glyph down by it, as a 10px margin does.
    let body = "<style>p::first-letter { initial-letter: 3 drop; \
                margin-top: max(10px, 1%) }</style>\
                <p style='margin: 0; width: 230px'>Abc<br>def<br>ghi</p>";
    assert_eq!(origins(body, &["A", "bc"]), [[0.0, 76.0], [80.0, 18.0]]);
}

#[test]
fn the_letter_is_sized_in_the_face_of_its_letter() {
    // The opening quote falls back to Ahem, but the letter keeps the face
    // and size it has without the quote.
    let style = "<style>p::first-letter { initial-letter: 3 drop; \
                 font-family: NoPunctuation, Ahem }</style>";
    let body = |text| format!("{style}<p style='margin: 0'>{text}<br>def<br>ghi</p>");
    let plain = origins(&body("Abc"), &["A", "bc"]);
    let quoted = origins(&body("\u{201C}Abc"), &["\u{201C}", "A", "bc"]);
    // 64px of cap height in a face whose cap height is 0.75em, rounded to
    // the 1/64px that glyph positions take.
    let size = 85.328125;
    assert_eq!(plain[0], [0.0, 66.171875]);
    assert_eq!(plain[1][0], size);
    assert_eq!(quoted, [plain[0], [size, plain[0][1]], [2.0 * size, 18.0]]);
}
