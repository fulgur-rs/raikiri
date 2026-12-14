//! A floated `::before` or `::after` of a block container is a float like
//! any other child of the element (CSS 2.1 §9.5, §12.1): it is placed at the
//! side of its line, the lines beside it are shortened, `clear` moves boxes
//! below it, and an element that establishes a formatting context grows to
//! hold it.
//!
//! The expected border boxes `[x, y, width, height]` of the elements with an
//! `id` are the ones Chromium computes for the same markup in an 800px by
//! 600px viewport with no body margin. The expected origins of the generated
//! text are where its lines are painted.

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
/// and the origins of the glyph runs of the generated text.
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

/// The float of a `::before` or `::after` of a paragraph is a float of the paragraph: its lines go around it (CSS 2.1 §9.5).
#[test]
fn floats_of_a_paragraph_push_its_lines_aside() {
    assert_rows(&[
        // Lines of the paragraph go around the float of a `::before`, after its margin.
        (
            r#"<style>.w::before{content:"xx";float:left;margin-right:5px}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [25.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0])],
        ),
        // An `::after` floats at the end of its line.
        (
            r#"<style>.w::after{content:"xx";float:right}</style><div class=w id=w style="width:100px"><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // Lines below the float take the whole width again.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w style="width:60px"><span id=a>AA AA AA AA</span></div>"#,
            &[("w", [0.0, 0.0, 60.0, 30.0]), ("a", [0.0, 0.0, 50.0, 30.0])],
            &[],
        ),
        // Both pseudo-elements float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}.w::after{content:"";float:right;width:20px;height:40px}</style><div class=w id=w style="width:100px"><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A right-to-left paragraph keeps a left float on the left.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w dir=rtl style="width:100px"><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [90.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // `clear` moves the float of an `::after` below the float before it.
        (
            r#"<style>.w::after{content:"";float:left;clear:left;width:30px;height:20px}</style><div class=w id=w style="width:100px"><span id=a>A</span></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [30.0, 0.0, 10.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // The element does not grow for its float: the next box goes around it.
        (
            r#"<style>.w::after{content:"";float:right;width:30px;height:20px}</style><div class=w id=w style="width:100px"><span id=a>AAAA AAAA AAAA</span></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 20.0]),
                ("a", [0.0, 0.0, 90.0, 20.0]),
                ("n", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// A generated float takes the size, margins, padding and border of its pseudo-element.
#[test]
fn generated_floats_are_sized_like_floats() {
    assert_rows(&[
        // A float with content is as wide as its content, with its padding and border.
        (
            r#"<style>.w::before{content:"xx yy";float:left;padding:2px;border:1px solid}</style><div class=w id=w style="width:100px"><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [56.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx yy", [3.0, 11.0])],
        ),
        // A percentage width resolves against the element.
        (
            r#"<style>.w::before{content:"";float:left;width:50%;height:10px}</style><div class=w id=w style="width:100px"><span id=a>AAAA</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [50.0, 0.0, 40.0, 10.0]),
            ],
            &[],
        ),
        // A float of a fixed width breaks its text into lines.
        (
            r#"<style>.w::before{content:"xxx yyy zzz";float:left;width:40px}</style><div class=w id=w style="width:100px"><span id=a>A</span></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [40.0, 0.0, 10.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[
                ("xxx ", [0.0, 8.0]),
                ("yyy ", [0.0, 18.0]),
                ("zzz", [0.0, 28.0]),
            ],
        ),
        // A percentage margin resolves against the element.
        (
            r#"<style>.w::before{content:"";float:right;width:20px;height:10px;margin-right:10%}</style><div class=w id=w style="width:100px"><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // `max-width` limits the border box with its padding.
        (
            r#"<style>.w::before{content:"xxxxxxxx";float:left;max-width:30px;padding:0 5px}</style><div class=w id=w style="width:100px"><span id=a>A</span></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("a", [40.0, 0.0, 10.0, 10.0]),
                ("n", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// The float of a block container with block children only is a float among them.
#[test]
fn floats_of_a_block_container_are_floats_among_its_children() {
    assert_rows(&[
        // A child that clears the float goes below it.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w><div id=c style="clear:left">C</div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 30.0]),
                ("c", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // A block child overlaps the float, and its lines go around it.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w><div id=c>C</div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("c", [0.0, 0.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // Only lines beside the float move.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w><p id=p style="margin:0">P</p><p id=q style="margin:0">Q</p><p id=r style="margin:0">R</p></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 30.0]),
                ("p", [0.0, 0.0, 800.0, 10.0]),
                ("q", [0.0, 10.0, 800.0, 10.0]),
                ("r", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // A flow root holds its float: it is as tall as the float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w style="display:flow-root"></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("n", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // An empty block does not grow for its float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 0.0]),
                ("n", [0.0, 0.0, 800.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// An element that establishes a formatting context grows to hold its float.
#[test]
fn the_element_contains_its_float_where_it_establishes_a_formatting_context() {
    assert_rows(&[
        // An inline block is as large as its float and its text.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w style="display:inline-block">A</div>"#,
            &[("w", [0.0, 0.0, 40.0, 20.0])],
            &[],
        ),
        // A float holds its own float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w style="float:left">A</div><span id=n>N</span>"#,
            &[
                ("w", [0.0, 0.0, 40.0, 20.0]),
                ("n", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A table cell holds its float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div style="display:table"><div class=w id=w style="display:table-cell"><span id=a>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 40.0, 20.0]),
                ("a", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A float shrinks to fit around its child and the child's float.
        (
            r#"<style>.w::before{content:"xxx";float:left;padding-right:5px}</style><div style="float:left" id=p><div class=w id=w><span id=a>AA</span></div></div>"#,
            &[
                ("p", [0.0, 0.0, 55.0, 10.0]),
                ("w", [0.0, 0.0, 55.0, 10.0]),
                ("a", [35.0, 0.0, 20.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// A pseudo-element that renders no float makes none.
#[test]
fn only_rendered_floats_have_a_box() {
    assert_rows(&[
        // A `::before` with `display: none` has no float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px;display:none}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // An absolutely positioned `::before` is no float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px;position:absolute}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// `order` places only flex and grid items: the float of a `::before` comes
/// before the other children, and that of an `::after` after them.
#[test]
fn generated_floats_keep_their_place_whatever_the_order() {
    assert_rows(&[
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div class=w id=w><p id=p style="order:-1;margin:0">P</p></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("p", [0.0, 0.0, 800.0, 10.0]),
            ],
            &[("P", [30.0, 8.0])],
        ),
        (
            r#"<style>.w::after{content:"";float:left;width:30px;height:20px}</style><div class=w id=w><p id=p style="order:1;margin:0">P</p><p id=q style="margin:0">Q</p></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("p", [0.0, 0.0, 800.0, 10.0]),
                ("q", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("P", [0.0, 8.0]), ("Q", [0.0, 18.0])],
        ),
    ]);
}

/// A generated float takes the size its `aspect-ratio` gives, and the size
/// of an image in its `content`.
#[test]
fn generated_floats_take_ratios_and_images() {
    assert_rows(&[
        (
            r#"<style>.w::before{content:"";float:left;height:20px;aspect-ratio:2}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:20px;aspect-ratio:1/2}</style><div class=w id=w><span id=a>A</span><div id=b style="clear:left">B</div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 50.0]),
                ("a", [20.0, 0.0, 10.0, 10.0]),
                ("b", [0.0, 40.0, 800.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.w::before{content:url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAKCAIAAAA7N+mxAAAAF0lEQVR4nGNkYPjPQC5gIlvnqOYRoxkAdvUBE7TcX1cAAAAASUVORK5CYII=);float:left}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [20.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.w::before{content:url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAKCAIAAAA7N+mxAAAAF0lEQVR4nGNkYPjPQC5gIlvnqOYRoxkAdvUBE7TcX1cAAAAASUVORK5CYII=) "x";float:left}</style><div class=w id=w><span id=a>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// The glyph runs of every page of the document that holds `body`, with the
/// index of their page.
fn paged_runs(body: &str) -> Vec<(usize, String, [f32; 2])> {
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
    result
        .pages()
        .enumerate()
        .flat_map(|(index, page)| {
            page.text_runs()
                .iter()
                .map(|run| (index, run.text.to_owned(), [run.origin.0, run.origin.1]))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_generated_float_moves_with_the_line_a_page_break_pushes() {
    let runs = paged_runs(
        "<style>.w::before{content:\"yy\";float:left} .w::after{content:\"xx\";float:right}</style>\
         <div style=\"height:595px\"></div><div class=w>AAA</div>",
    );
    assert!(
        runs.iter().any(|(page, text, origin)| *page == 1
            && text == "xx"
            && (origin[0] - 780.0).abs() <= 0.5
            && (origin[1] - 8.0).abs() <= 0.5),
        "{runs:?}"
    );
}

#[test]
fn generated_floats_of_a_positioned_paragraph_with_blocks_are_paginated() {
    let runs = paged_runs(
        "<style>.w::before{content:\"bb\";float:left} \
         .w::after{content:\"aa\";float:right}</style>\
         <div style=\"position:absolute;top:0;width:200px\"><div class=w>\
         <span>text<div style=\"height:700px\">block</div>more</span></div></div>",
    );
    for text in ["bb", "aa", "text", "more"] {
        assert!(
            runs.iter().any(|(_, run, _)| run == text),
            "{text}: {runs:?}"
        );
    }
}

#[test]
fn a_generated_float_on_a_later_line_moves_with_it_to_the_next_page() {
    let runs = paged_runs(
        "<style>.w::before{content:\"yy\";float:left} .w::after{content:\"xx\";float:right}</style>\
         <div style=\"height:585px\"></div><div class=w style=\"width:60px;orphans:1;widows:1\">AAA <span>BBB</span></div>",
    );
    assert!(
        runs.iter().any(|(page, text, origin)| *page == 0
            && text == "yy"
            && origin[0].abs() <= 0.5
            && (origin[1] - 593.0).abs() <= 0.5),
        "{runs:?}"
    );
    assert!(
        runs.iter().any(|(page, text, origin)| *page == 1
            && text == "xx"
            && (origin[0] - 40.0).abs() <= 0.5
            && (origin[1] - 8.0).abs() <= 0.5),
        "{runs:?}"
    );
}

/// The float of a `::before` or `::after` of an inline element is a float of
/// the paragraph the element sits in, anchored where the element starts or
/// ends (CSS 2.1 §9.5.1).
#[test]
fn floats_of_an_inline_element_are_floats_of_its_paragraph() {
    assert_rows(&[
        // The float and its margin push the element's text and what follows.
        (
            r#"<style>.w::before{content:"xx";float:left;margin-right:5px}</style><div id=w><span class=w id=s>A</span> <b id=b>B</b></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("s", [25.0, 0.0, 10.0, 10.0]),
                ("b", [45.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0])],
        ),
        // An `::after` float shortens the lines from the right.
        (
            r#"<style>.w::after{content:"";float:right;width:30px;height:20px}</style><div id=w style="width:100px"><span class=w id=s>AAAA AAAA AAAA</span></div><div id=n>N</div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 20.0]),
                ("s", [0.0, 0.0, 90.0, 20.0]),
                ("n", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // A float of a nested element anchored after text on the line.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div id=w style="width:100px">X<span><span class=w id=s>A</span></span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A right-to-left paragraph.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div id=w dir=rtl style="width:100px"><span class=w id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("s", [90.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // An inline-block in a paragraph holds the floats of its own
        // pseudo-elements and of the inline elements inside it.
        (
            r#"<style>.w::before{content:"";float:left;width:20px;height:10px}</style><div id=w style="width:200px">XX <span id=i class=w style="display:inline-block;width:60px">A<span id=a>B</span></span> Y</div>"#,
            &[
                ("i", [30.0, 0.0, 60.0, 10.0]),
                ("a", [60.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:20px;height:10px}</style><div id=w style="width:200px">XX <span id=i style="display:inline-block;width:60px">A<span class=w id=a>B</span></span> Y</div>"#,
            &[
                ("i", [30.0, 0.0, 60.0, 10.0]),
                ("a", [60.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // The paragraph of an anonymous table cell holds the float.
        (
            r#"<style>.w::before{content:"xx";float:left}</style><div id=w style="display:table;width:100px"><span class=w id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 10.0]),
                ("s", [20.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0])],
        ),
        // The anonymous cell of the paragraph follows a cell, or a row.
        (
            r#"<style>.w::before{content:"xx";float:left}</style><div id=w style="display:table;width:200px"><div id=c style="display:table-cell;width:50px;height:30px">C</div><span class=w id=s>A</span></div>"#,
            &[("s", [70.0, 0.0, 10.0, 10.0])],
            &[("xx", [50.0, 8.0])],
        ),
        (
            r#"<style>.w::before{content:"xx";float:left}</style><div id=w style="display:table;width:200px"><div style="display:table-row"><div id=c style="display:table-cell;height:30px">C</div></div><span class=w id=s>A</span></div>"#,
            &[("s", [20.0, 30.0, 10.0, 10.0])],
            &[("xx", [0.0, 38.0])],
        ),
        // The paragraph of an inline-block holds the float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div id=w style="display:inline-block;width:100px"><span class=w id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 100.0, 20.0]),
                ("s", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

/// A percentage padding of a generated float or item resolves against the
/// same containing block as its percentage width (CSS Box 4 §3.2), and adds
/// to its border box.
#[test]
fn percentage_padding_of_generated_boxes_resolves_against_the_container() {
    assert_rows(&[
        // A float with content, a percentage width and a percentage padding.
        (
            r#"<style>.w::before{content:"x";float:left;width:10%;padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A fixed width with a percentage padding.
        (
            r#"<style>.w::before{content:"";float:left;width:20px;padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // The float of an inline element.
        (
            r#"<style>.w::before{content:"";float:left;width:10%;padding-left:10%;height:10px}</style><div id=w style="width:200px"><span class=w id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A flex item.
        (
            r#"<style>.w::before{content:"";width:10%;padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // A flex item with a percentage `flex-basis`.
        (
            r#"<style>.w::before{content:"";flex-basis:10%;padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("s", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // The length stays the floor of the float's or grid item's width
        // where the container is sized from its content, and the percentage
        // counts as zero there.
        (
            r#"<style>.w::before{content:"";float:left;width:20px;padding-left:10%;height:10px}</style><div id=o style="float:left"><div id=w class=w></div></div>"#,
            &[("o", [0.0, 0.0, 20.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";width:20px;padding-left:10%;height:10px}</style><div id=w class=w style="display:inline-grid"><span id=s>A</span></div>"#,
            &[
                ("w", [0.0, 0.0, 20.0, 20.0]),
                ("s", [0.0, 10.0, 20.0, 10.0]),
            ],
            &[],
        ),
        // A flex item with a length and a percentage padding, which shrinks
        // to fit, also as a scroll container.
        (
            r#"<style>.w::before{content:"";width:20px;padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[("s", [40.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";width:200px;padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:100px"><span id=s>A</span></div>"#,
            &[("s", [90.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";width:200px;padding-left:10%;overflow:hidden;height:10px}</style><div id=w class=w style="display:flex;width:100px"><span id=s>A</span></div>"#,
            &[("s", [90.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        // A `calc()` padding that resolves below zero is zero, and one that
        // stays above it adds its terms.
        (
            r#"<style>.w::before{content:"";width:100px;padding-left:calc(10% - 30px);height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[("s", [100.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:100px;padding-left:calc(10% - 30px);height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [100.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:20px;padding-left:calc(10% + 5px);height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [45.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        // A `calc()` width that resolves below zero is zero before the
        // percentage padding is added.
        (
            r#"<style>.w::before{content:"";float:left;width:calc(10% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [20.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:calc(20% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [30.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";width:calc(10% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[("s", [20.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:0;min-width:calc(10% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [20.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:calc(10% - 30px);padding-left:5px;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [5.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:50px;max-width:calc(10% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [20.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        // So is a `calc()` flex basis of a scroll container, along either
        // axis.
        (
            r#"<style>.w::before{content:"";flex:0 0 calc(10% - 30px);padding-left:10%;overflow:hidden;height:10px}</style><div id=w class=w style="display:flex;width:200px"><span id=s>A</span></div>"#,
            &[("s", [20.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        // An item that is not a scroll container keeps its content as its
        // minimum.
        (
            r#"<style>.w::before{content:"xxxxxxxx";flex:0 1 100px;max-width:calc(100% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px;font:10px/10px Ahem"><span id=s style="flex:0 0 150px">A</span></div>"#,
            &[("s", [100.0, 0.0, 150.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"xxxxxxxx";flex:0 0 calc(20% - 30px);padding-left:10%;height:10px}</style><div id=w class=w style="display:flex;width:200px;font:10px/10px Ahem"><span id=s>A</span></div>"#,
            &[("s", [100.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";flex:0 0 calc(10% - 30px);padding-top:10px;overflow:hidden;width:10px}</style><div id=w class=w style="display:flex;flex-direction:column;width:200px;height:200px"><span id=s>A</span></div>"#,
            &[("s", [0.0, 10.0, 200.0, 10.0])],
            &[],
        ),
        // `max-width` limits the width, also where the float is sized from
        // its content.
        (
            r#"<style>.w::before{content:"";float:left;width:200px;max-width:50px;padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [70.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:200px;max-width:50px;padding-left:10%;height:10px}</style><div id=o style="float:left"><div id=w class=w></div></div>"#,
            &[("o", [0.0, 0.0, 50.0, 10.0])],
            &[],
        ),
        // A percentage `max-width` limits the width against the container.
        (
            r#"<style>.w::before{content:"";float:left;width:200px;max-width:50%;padding-left:10%;height:10px}</style><div id=w class=w style="width:200px"><span id=s>A</span></div>"#,
            &[("s", [120.0, 0.0, 10.0, 10.0])],
            &[],
        ),
        // A flex item in a vertical writing mode.
        (
            r#"<style>.w::before{content:"";width:10%;padding-left:10%;height:10px}</style><div style="writing-mode:vertical-lr;height:300px"><div id=w class=w style="display:flex;width:200px;height:200px"><span id=s>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 200.0]),
                ("s", [0.0, 10.0, 200.0, 10.0]),
            ],
            &[],
        ),
    ]);
}
