//! A floated `::first-letter` is a float (CSS Pseudo-Elements 4 §2.2.3):
//! the letter is laid out in a box of its own beside the paragraph's lines,
//! which flow around it, and later boxes clear it. The letter may come from
//! generated text or from a paragraph nested in the element.
//!
//! The expected border boxes `[x, y, width, height]` of the elements with an
//! `id` are the ones Chromium computes for the same markup in an 800px by
//! 600px viewport with no body margin. The expected origins of the glyph
//! runs are where Chromium paints that text: the inline start of the run and
//! its baseline (Ahem's baseline is 0.8em below the top of its glyphs).

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// What the first page of an 800x600 document that holds `body` lays out:
/// the border boxes `[x, y, width, height]` of the elements with an `id`,
/// and the text of each glyph run with its origin.
type Laid = (Vec<(String, [f32; 4])>, Vec<(String, [f32; 2])>);

fn laid_out(body: &str) -> Laid {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 10px/10px Ahem }}</style>{body}"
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

/// Markup, the border boxes Chromium gives the elements with an `id` in it,
/// and the origins of some of the glyph runs it lays out.
type Row<'a> = (
    &'a str,
    &'a [(&'a str, [f32; 4])],
    &'a [(&'a str, [f32; 2])],
);

fn close(got: &[f32], want: &[f32]) -> bool {
    got.iter()
        .zip(want)
        .all(|(got, want)| (got - want).abs() <= 0.5)
}

fn assert_rows(rows: &[Row<'_>]) {
    let failures: Vec<_> = rows
        .iter()
        .filter_map(|(body, want_boxes, want_runs)| {
            let (boxes, runs) = laid_out(body);
            let boxes_match = want_boxes.iter().all(|(id, want)| {
                boxes
                    .iter()
                    .any(|(got_id, got)| got_id == id && close(got, want))
            });
            let runs_match = want_runs.iter().all(|(text, want)| {
                runs.iter()
                    .any(|(got_text, got)| got_text == text && close(got, want))
            });
            (!boxes_match || !runs_match).then(|| {
                format!("{body}\n  expected {want_boxes:?} {want_runs:?}\n  got {boxes:?} {runs:?}")
            })
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_lines_of_the_paragraph_flow_around_the_floated_letter() {
    assert_rows(&[
        (
            "<style>#d::first-letter{float:left;font-size:30px}</style>\
             <div id=d style='width:100px'>ab cd ef gh ij kl</div><div id=n>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 20.0]),
                ("n", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[
                ("a", [0.0, 14.0]),
                ("b cd ef ", [30.0, 8.0]),
                ("gh ij kl", [0.0, 18.0]),
            ],
        ),
        (
            "<style>#d::first-letter{float:left;font-size:30px;line-height:30px}</style>\
             <div id=d style='width:100px'>ab cd ef gh ij kl mn op</div>\
             <div id=n style='clear:left'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 40.0]),
                ("n", [0.0, 40.0, 800.0, 10.0]),
            ],
            &[
                ("a", [0.0, 24.0]),
                ("b cd ef ", [30.0, 8.0]),
                ("gh ij ", [30.0, 18.0]),
                ("kl mn ", [30.0, 28.0]),
                ("op", [0.0, 38.0]),
            ],
        ),
        (
            "<style>#d::first-letter{float:right;font-size:20px}</style>\
             <div id=d style='width:100px'>ab cd ef gh</div>",
            &[("d", [0.0, 0.0, 100.0, 20.0])],
            &[
                ("a", [80.0, 11.0]),
                ("b cd ef ", [0.0, 8.0]),
                ("gh", [0.0, 18.0]),
            ],
        ),
        (
            "<style>p::first-letter{float:left;font-size:20px;line-height:20px}</style>\
             <p id=p style='margin:0;width:100px'>ab cd ef gh ij</p>",
            &[("p", [0.0, 0.0, 100.0, 20.0])],
            &[
                ("a", [0.0, 16.0]),
                ("b cd ef ", [20.0, 8.0]),
                ("gh ij", [20.0, 18.0]),
            ],
        ),
    ]);
}

#[test]
fn a_later_block_clears_the_floated_letter() {
    assert_rows(&[(
        "<style>#d::first-letter{float:left;font-size:30px;line-height:30px}</style>\
         <div id=d>ab</div><div id=n style='clear:left'>x</div><div id=m>y</div>",
        &[
            ("d", [0.0, 0.0, 800.0, 10.0]),
            ("n", [0.0, 30.0, 800.0, 10.0]),
            ("m", [0.0, 40.0, 800.0, 10.0]),
        ],
        &[("a", [0.0, 24.0]), ("b", [30.0, 8.0])],
    )]);
}

#[test]
fn the_float_takes_the_margins_and_padding_of_the_letter() {
    assert_rows(&[(
        "<style>#d::first-letter{float:left;font-size:20px;margin-right:5px;padding:0 3px}</style>\
         <div id=d style='width:100px'>ab cd ef gh</div>",
        &[("d", [0.0, 0.0, 100.0, 20.0])],
        &[
            ("a", [3.0, 11.0]),
            ("b cd ", [31.0, 8.0]),
            ("ef gh", [0.0, 18.0]),
        ],
    )]);
}

#[test]
fn punctuation_floats_with_the_letter_it_belongs_to() {
    assert_rows(&[
        (
            "<style>#d::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'>(ab) cd ef</div>",
            &[("d", [0.0, 0.0, 100.0, 20.0])],
            &[
                ("(a", [0.0, 11.0]),
                ("b) cd ", [40.0, 8.0]),
                ("ef", [0.0, 18.0]),
            ],
        ),
        // As in Chromium, only the punctuation in the first text floats when
        // the letter is in another element.
        (
            "<style>#d::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'>(<span id=s>a</span>b cd</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("s", [20.0, 0.0, 10.0, 10.0]),
            ],
            &[("(", [0.0, 11.0]), ("a", [20.0, 8.0])],
        ),
    ]);
}

#[test]
fn the_letter_of_generated_text_or_of_a_nested_paragraph_floats() {
    assert_rows(&[
        (
            "<style>#d::before{content:'zy'} #d::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'>ab cd</div>",
            &[("d", [0.0, 0.0, 100.0, 10.0])],
            &[("z", [0.0, 11.0]), ("ab cd", [30.0, 8.0])],
        ),
        (
            "<style>#d::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'><p id=p style='margin:0'>ab cd</p></div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("p", [0.0, 0.0, 100.0, 10.0]),
            ],
            &[("a", [0.0, 11.0]), ("b cd", [20.0, 8.0])],
        ),
    ]);
}

#[test]
fn the_text_of_a_floated_before_is_no_part_of_the_first_letter() {
    assert_rows(&[
        (
            "<style>#d::before{content:'zy';float:left} \
             #d::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'>ab cd</div><div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[
                ("zy", [0.0, 8.0]),
                ("a", [20.0, 11.0]),
                ("b cd", [40.0, 8.0]),
            ],
        ),
        (
            "<style>#d::before{content:'zy';float:left} #d::first-letter{font-size:20px}</style>\
             <div id=d style='width:100px'>ab cd</div><div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 13.0]),
                ("n", [0.0, 13.0, 800.0, 10.0]),
            ],
            &[
                ("zy", [0.0, 8.0]),
                ("a", [20.0, 11.0]),
                ("b cd", [40.0, 11.0]),
            ],
        ),
    ]);
}

#[test]
fn the_float_of_the_letter_takes_the_text_indent_of_its_first_line() {
    assert_rows(&[(
        "<style>#d::first-letter{float:left;font-size:20px}</style>\
         <div id=d style='width:200px;text-indent:15px'>ab cd</div>\
         <div id=n style='clear:both'>x</div>",
        &[
            ("d", [0.0, 0.0, 200.0, 10.0]),
            ("n", [0.0, 10.0, 800.0, 10.0]),
        ],
        &[("a", [15.0, 11.0]), ("b cd", [50.0, 8.0])],
    )]);
}

#[test]
fn an_element_without_a_letter_lays_out_no_float() {
    assert_rows(&[(
        "<style>#d::first-letter{float:left;padding:10px;background:red}</style>\
         <div id=d style='width:100px'></div><div id=n>x</div>",
        &[
            ("d", [0.0, 0.0, 100.0, 0.0]),
            ("n", [0.0, 0.0, 800.0, 10.0]),
        ],
        &[("x", [0.0, 8.0])],
    )]);
}

#[test]
fn the_float_takes_the_font_size_of_the_letters_parent() {
    assert_rows(&[
        (
            "<style>#d::first-letter{float:left;margin-right:1em;padding-left:0.5em}</style>\
             <div id=d style='width:200px'><span style='font-size:20px'>ab</span> cd ef</div>\
             <div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 200.0, 13.0]),
                ("n", [0.0, 13.0, 800.0, 10.0]),
            ],
            &[("a", [10.0, 11.0]), ("b", [50.0, 11.0])],
        ),
        (
            "<style>#d::first-letter{float:left;margin-right:1em} \
             #d::first-line{font-size:20px}</style>\
             <div id=d style='width:200px'>ab cd</div><div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 200.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("a", [0.0, 11.0]), ("b cd", [40.0, 11.0])],
        ),
    ]);
}

#[test]
fn an_inside_marker_stays_on_the_line_after_the_floated_letter() {
    assert_rows(&[
        (
            "<style>#d::first-letter{float:left;font-size:20px} #d{list-style:inside square}</style>\
             <ul style='margin:0;padding:0'><li id=d style='width:100px'>ab cd</li></ul>\
             <div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("a", [0.0, 11.0]), ("b cd", [34.0, 8.0])],
        ),
        (
            "<style>#d::first-letter{float:left;font-size:20px} #d{list-style:inside decimal}</style>\
             <ol style='margin:0;padding:0'><li id=d style='width:100px'>ab cd</li></ol>\
             <div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[
                ("a", [0.0, 11.0]),
                ("1.", [20.0, 8.0]),
                ("b cd", [50.0, 8.0]),
            ],
        ),
    ]);
}

#[test]
fn a_blockified_inline_element_floats_its_letter() {
    assert_rows(&[
        (
            "<style>#s::first-letter{float:left;font-size:20px}</style>\
             <div style='display:flex;width:100px'><span id=s style='width:100px'>ab cd ef gh</span></div>\
             <div id=n>x</div>",
            &[
                ("s", [0.0, 0.0, 100.0, 20.0]),
                ("n", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[
                ("a", [0.0, 11.0]),
                ("b cd ef ", [20.0, 8.0]),
                ("gh", [0.0, 18.0]),
            ],
        ),
        (
            "<style>#s::first-letter{float:left;font-size:20px}</style>\
             <div style='position:relative;height:50px'>\
             <span id=s style='position:absolute;width:100px'>ab cd ef gh</span></div>",
            &[("s", [0.0, 0.0, 100.0, 20.0])],
            &[
                ("a", [0.0, 11.0]),
                ("b cd ef ", [20.0, 8.0]),
                ("gh", [0.0, 18.0]),
            ],
        ),
        // An inline element has no `::first-letter`.
        (
            "<style>#s::first-letter{float:left;font-size:20px}</style>\
             <div id=d style='width:100px'><span id=s>ab cd</span></div>",
            &[("d", [0.0, 0.0, 100.0, 10.0])],
            &[("ab cd", [0.0, 8.0])],
        ),
    ]);
}

#[test]
fn the_float_takes_the_padding_and_border_of_the_letter_on_both_axes() {
    assert_rows(&[
        // A percentage resolves against the width of the paragraph's
        // containing block, not of the float.
        (
            "<style>#d::first-letter{float:left;font-size:20px;padding:0 10%}</style>\
             <div id=d style='width:100px'>ab cd ef</div>",
            &[("d", [0.0, 0.0, 100.0, 20.0])],
            &[
                ("a", [10.0, 11.0]),
                ("b cd ", [40.0, 8.0]),
                ("ef", [0.0, 18.0]),
            ],
        ),
        (
            "<style>#d::first-letter{float:left;font-size:20px;line-height:20px;padding:10px 0}</style>\
             <div id=d style='width:100px'>ab cd ef</div><div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 10.0]),
                ("n", [0.0, 40.0, 800.0, 10.0]),
            ],
            &[("a", [0.0, 26.0]), ("b cd ef", [20.0, 8.0])],
        ),
        (
            "<style>#d::first-letter{float:left;font-size:20px;line-height:20px;\
             border:3px solid;padding:2px 5%}</style>\
             <div id=d style='width:100px'>ab cd ef</div><div id=n style='clear:both'>x</div>",
            &[
                ("d", [0.0, 0.0, 100.0, 20.0]),
                ("n", [0.0, 30.0, 800.0, 10.0]),
            ],
            &[
                ("a", [8.0, 21.0]),
                ("b cd ", [36.0, 8.0]),
                ("ef", [36.0, 18.0]),
            ],
        ),
    ]);
}
