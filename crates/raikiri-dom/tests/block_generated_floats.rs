//! A floated `::before` or `::after` of a block container whose children are
//! block-level is a float among those children (CSS 2.1 §9.5): later lines
//! and boxes flow around it, `clear` moves below it, a block formatting
//! context root grows to hold it, and its generated content is laid out and
//! painted where it floats.
//!
//! The expected border boxes `[x, y, width, height]` of the elements with an
//! `id` are the ones Chromium computes for the same markup in an 800px by
//! 600px viewport with no body margin. The expected origins of the generated
//! text are where Chromium paints it.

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

#[test]
fn a_floated_pseudo_element_is_a_float_among_block_children() {
    assert_rows(&[
        // A box that clears the float of the `::before` moves below it.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div id=w class=w><div id=a style="clear:left">A</div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 30.0]),
                ("a", [0.0, 20.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // The lines of a later block flow around the float, whose text is
        // laid out where it floats.
        (
            r#"<style>.w::before{content:"xx";float:left}</style><div id=w class=w><div id=a><span id=s>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 10.0]),
                ("a", [0.0, 0.0, 800.0, 10.0]),
                ("s", [20.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0]), ("A", [20.0, 8.0])],
        ),
        // A line too wide for the room beside the float goes below it.
        (
            r#"<style>.w::before{content:"";float:left;width:10px;height:30px}</style><div id=w class=w><p id=p style="margin:0;width:15px"><span id=s>A</span></p><div id=z>Z</div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 50.0]),
                ("p", [0.0, 0.0, 15.0, 40.0]),
                ("s", [0.0, 30.0, 10.0, 10.0]),
                ("z", [0.0, 40.0, 800.0, 10.0]),
            ],
            &[],
        ),
        // The float of the `::after` comes after the last child.
        (
            r#"<style>.w::after{content:"y";float:right}</style><div id=w class=w><div id=a>A</div><div id=b><span id=s>BBB</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 0.0, 800.0, 10.0]),
                ("b", [0.0, 10.0, 800.0, 10.0]),
                ("s", [0.0, 10.0, 30.0, 10.0]),
            ],
            &[("y", [790.0, 28.0])],
        ),
        // The float takes the margins, borders and padding of the
        // pseudo-element.
        (
            r#"<style>.w::before{content:"xx";float:left;margin:3px 5px;padding:2px;border:1px solid}</style><div id=w class=w style="display:flow-root"><div id=a><span id=s>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 22.0]),
                ("a", [0.0, 0.0, 800.0, 10.0]),
                ("s", [36.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [8.0, 14.0]), ("A", [36.0, 8.0])],
        ),
        // A percentage width resolves against the owner, and a block
        // formatting context root keeps beside the float.
        (
            r#"<style>.w::before{content:"xx";float:right;width:50%;height:15px}</style><div id=w class=w style="width:200px"><div id=a style="overflow:hidden;height:10px">A</div></div>"#,
            &[
                ("w", [0.0, 0.0, 200.0, 10.0]),
                ("a", [0.0, 0.0, 100.0, 10.0]),
            ],
            &[("xx", [100.0, 8.0])],
        ),
        // Both pseudo-elements float, the `::after` beside the `::before`.
        (
            r#"<style>.w::before{content:"xx";float:left}.w::after{content:"yy";float:left}</style><div id=w class=w style="display:flow-root"><div id=a style="height:5px"></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 15.0]),
                ("a", [0.0, 0.0, 800.0, 5.0]),
            ],
            &[("xx", [0.0, 8.0]), ("yy", [20.0, 13.0])],
        ),
        // A float with `clear` moves below an earlier float.
        (
            r#"<style>.w::after{content:"";float:left;clear:left;width:30px;height:20px}</style><div id=w class=w style="display:flow-root"><div id=f style="float:left;width:10px;height:10px"></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 30.0]),
                ("f", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // `box-sizing: border-box` sizes the float's border box.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px;box-sizing:border-box;padding:5px}</style><div id=w class=w style="display:flow-root"><div id=a><span id=s>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("s", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        // `order` does not apply in a block container: the `::before` floats
        // before the first child and the `::after` after the last.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px;order:1}.w::after{content:"";float:left;width:30px;height:20px;order:-1}</style><div id=w class=w style="display:flow-root"><div id=a style="order:-1"><span id=s>A</span></div><div id=b style="height:30px"></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 60.0]),
                ("s", [30.0, 0.0, 10.0, 10.0]),
                ("b", [0.0, 10.0, 800.0, 30.0]),
            ],
            &[],
        ),
        // A right float on the start side of a right-to-left owner.
        (
            r#"<style>.w::before{content:"";float:right;width:30px;height:20px}</style><div id=w class=w style="direction:rtl;display:flow-root"><div id=a><span id=s>A</span></div></div>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("s", [760.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

#[test]
fn a_floated_pseudo_element_sizes_its_owner() {
    assert_rows(&[
        // A block formatting context root without children of its own holds
        // the float.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><div id=w class=w style="display:flow-root"></div>"#,
            &[("w", [0.0, 0.0, 800.0, 20.0])],
            &[],
        ),
        (
            r#"<style>.w::before{content:"xx yy";float:left;width:min-content}</style><div id=w class=w style="display:flow-root"></div>"#,
            &[("w", [0.0, 0.0, 800.0, 20.0])],
            &[("yy", [0.0, 18.0])],
        ),
        // The float counts toward the width of a shrink-to-fit ancestor.
        (
            r#"<style>.w::before{content:"xx";float:left}</style><div id=o style="display:inline-block"><div id=w class=w><div id=a>AAAA</div></div></div>"#,
            &[("o", [0.0, 0.0, 40.0, 20.0]), ("a", [0.0, 0.0, 40.0, 20.0])],
            &[("xx", [0.0, 8.0]), ("AAAA", [0.0, 18.0])],
        ),
        // Table cells and list items hold floats as well.
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><table><tr><td id=w class=w><div id=a><span id=s>A</span></div></td></tr></table>"#,
            &[
                ("w", [2.0, 2.0, 32.0, 32.0]),
                ("a", [3.0, 3.0, 30.0, 30.0]),
                ("s", [3.0, 23.0, 10.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.w::before{content:"";float:left;width:30px;height:20px}</style><ul style="margin:0;padding:0;list-style:none"><li id=w class=w style="display:flow-root"><div id=a><span id=s>A</span></div></li></ul>"#,
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("s", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
    ]);
}
