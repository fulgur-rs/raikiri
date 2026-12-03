//! The `::before` and `::after` of a flex or grid container are items of the
//! container (CSS 2.1 §12.1, CSS Flexbox 1 §4, CSS Grid 1 §6): they are
//! blockified, placed among the other items by `order`, sized and stretched
//! like them, and take the item's margins, flexible lengths and grid
//! placement. `float` does not apply to them.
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
fn flex_container_pseudo_elements_are_items() {
    assert_rows(&[
        // The `::before` is the first item and the `::after` the last.
        (
            r#"<style>.f::before{content:"x"}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 10.0]),
                ("a", [10.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::after{content:"x"}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 10.0]),
                ("a", [0.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [10.0, 8.0])],
        ),
        // In a column, the item is a line of its own.
        (
            r#"<style>.f::before{content:"x"}</style><div id=f class=f style="display:flex;flex-direction:column"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        // Both items of a wrapping container that is too narrow for them.
        (
            r#"<style>.f::before{content:"x"}.f::after{content:"y"}</style><div id=f class=f style="display:flex;flex-wrap:wrap;width:20px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 20.0, 20.0]),
                ("a", [10.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0]), ("y", [0.0, 18.0])],
        ),
        // Text of the container itself is an item after the `::before` one.
        (
            r#"<style>.f::before{content:"x"}</style><div id=f class=f style="display:flex">text</div>"#,
            &[("f", [0.0, 0.0, 800.0, 10.0])],
            &[("x", [0.0, 8.0]), ("text", [10.0, 8.0])],
        ),
    ]);
}

#[test]
fn generated_items_are_blockified_and_sized_like_items() {
    assert_rows(&[
        // An empty inline `::before` with a size is a block-level item.
        (
            r#"<style>.f::before{content:"";width:20px;height:20px;background:red}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [20.0, 0.0, 10.0, 20.0]),
            ],
            &[],
        ),
        // Its margins, padding and border.
        (
            r#"<style>.f::before{content:"x";margin-right:7px;padding:3px;border:2px solid}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [27.0, 0.0, 10.0, 20.0]),
            ],
            &[("x", [5.0, 13.0])],
        ),
        // A percentage width refers to the container, and a percentage
        // margin to its width.
        (
            r#"<style>.f::before{content:"xx";width:50%}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [100.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";margin:3px 5%}</style><div id=f class=f style="display:flex;width:100px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 100.0, 16.0]),
                ("a", [20.0, 0.0, 10.0, 16.0]),
            ],
            &[("x", [5.0, 11.0])],
        ),
        // A flexible length, and an `auto` margin.
        (
            r#"<style>.f::before{content:"x";flex:1}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [190.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";margin-left:auto}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [190.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [180.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex:1;background:red}</style><div id=f class=f style="display:flex;flex-direction:column;height:50px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 50.0]),
                ("a", [0.0, 40.0, 800.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"";flex:1;border-top:2px solid red;align-self:center}</style><div id=f class=f style="display:flex;width:100px;height:20px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 100.0, 20.0]),
                ("a", [90.0, 0.0, 10.0, 20.0]),
            ],
            &[],
        ),
    ]);
}

#[test]
fn generated_items_follow_order() {
    assert_rows(&[
        (
            r#"<style>.f::before{content:"x";order:2}</style><div id=f class=f style="display:flex"><div id=a>A</div><div id=b>B</div></div>"#,
            &[
                ("a", [0.0, 0.0, 10.0, 10.0]),
                ("b", [10.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [20.0, 8.0])],
        ),
        // The `::before` item comes before the items of its `order`, the
        // `::after` one after them.
        (
            r#"<style>.f::after{content:"x";order:-1}.f::before{content:"y";order:1}</style><div id=f class=f style="display:flex"><div id=a>A</div><div id=b style="order:1">B</div></div>"#,
            &[
                ("a", [10.0, 0.0, 10.0, 10.0]),
                ("b", [30.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0]), ("y", [20.0, 8.0])],
        ),
        // The two items keep their own `order` between them, before the
        // other items and in a container with no other items.
        (
            r#"<style>.f::before{content:"x";order:2}.f::after{content:"y";order:1}</style><div id=f class=f style="display:flex"><div id=a style="order:3">A</div></div>"#,
            &[("a", [20.0, 0.0, 10.0, 10.0])],
            &[("y", [0.0, 8.0]), ("x", [10.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";order:1}.f::after{content:"y"}</style><div id=f class=f style="display:flex"></div>"#,
            &[("f", [0.0, 0.0, 800.0, 10.0])],
            &[("y", [0.0, 8.0]), ("x", [10.0, 8.0])],
        ),
    ]);
}

#[test]
fn grid_container_pseudo_elements_are_items() {
    assert_rows(&[
        (
            r#"<style>.f::before{content:"x"}</style><div id=f class=f style="display:grid"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";padding:5px;background:red}</style><div id=f class=f style="display:grid;grid-template-columns:40px 40px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [40.0, 0.0, 40.0, 20.0]),
            ],
            &[("x", [5.0, 13.0])],
        ),
        (
            r#"<style>.f::before{content:"x";grid-column:2}</style><div id=f class=f style="display:grid;grid-template-columns:30px 30px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 10.0, 30.0, 10.0]),
            ],
            &[("x", [30.0, 8.0])],
        ),
        (
            r#"<style>.f::before,.f::after{content:"x"}</style><div id=f class=f style="display:grid;grid-template-columns:repeat(3,20px);gap:5px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 10.0]),
                ("a", [25.0, 0.0, 20.0, 10.0]),
            ],
            &[("x", [0.0, 8.0]), ("x", [50.0, 8.0])],
        ),
    ]);
}

#[test]
fn float_does_not_apply_to_generated_items() {
    assert_rows(&[
        (
            r#"<style>.f::before{content:"x";float:left}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 10.0]),
                ("a", [10.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";float:right;background:red;width:20px}</style><div id=f class=f style="display:grid"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
    ]);
}

#[test]
fn display_contents_generated_content_has_no_box() {
    assert_rows(&[
        // The pseudo-element has no box: its text is an anonymous item with
        // the initial `order`, `flex-grow` and size.
        (
            r#"<style>.f::before{content:"xx";display:contents;width:100px;order:5;flex-grow:1}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 10.0]),
                ("a", [20.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [0.0, 8.0])],
        ),
        // Nor does its grid placement apply: the anonymous item is placed
        // automatically after the other items.
        (
            r#"<style>.f::after{content:"xx";display:contents;order:-1;grid-column:2}</style><div id=f class=f style="display:grid;grid-template-columns:50px 50px"><div id=a>A</div><div id=b>B</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 0.0, 50.0, 10.0]),
                ("b", [50.0, 0.0, 50.0, 10.0]),
            ],
            &[("xx", [0.0, 18.0])],
        ),
        // Without a box, its margins, borders and padding do not apply, in
        // an item or in block flow (CSS Display 3 §2.5).
        (
            r#"<style>.f::before{content:"xx";display:contents;padding:0 7px}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[("a", [20.0, 0.0, 10.0, 10.0])],
            &[("xx", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"xx";display:contents;margin-left:30px;background:red}</style><div class=f><span id=a>A</span></div>"#,
            &[("a", [20.0, 0.0, 10.0, 10.0])],
            &[("xx", [0.0, 8.0]), ("A", [20.0, 8.0])],
        ),
        (
            r#"<style>.f::after{content:"xx";display:contents;margin-left:30px;padding-top:20px;border:2px solid red}</style><div class=f><span id=a>A</span></div><div id=b>B</div>"#,
            &[
                ("a", [0.0, 0.0, 10.0, 10.0]),
                ("b", [0.0, 10.0, 800.0, 10.0]),
            ],
            &[("A", [0.0, 8.0]), ("xx", [10.0, 8.0])],
        ),
        // Nor do they make a line of blank content: the block stays empty
        // and the margins around it collapse through it.
        (
            r#"<div id=p style="margin-bottom:20px">P</div><style>.f::before{content:"";display:contents;padding:0 5px}</style><div id=f class=f></div><div id=b style="margin-top:20px">B</div>"#,
            &[
                ("f", [0.0, 30.0, 800.0, 0.0]),
                ("b", [0.0, 30.0, 800.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<div id=p style="margin-bottom:20px">P</div><style>.f::before{content:" ";display:contents;margin:0 5px;border-left:3px solid red}</style><div id=f class=f></div><div id=b style="margin-top:20px">B</div>"#,
            &[
                ("f", [0.0, 30.0, 800.0, 0.0]),
                ("b", [0.0, 30.0, 800.0, 10.0]),
            ],
            &[],
        ),
    ]);
}

#[test]
fn generated_items_take_percentage_calc_and_keyword_sizes() {
    assert_rows(&[
        // A percentage width with padding: the item is 25% of the container
        // plus the padding.
        (
            r#"<style>.f::before{content:"xx";padding:0 5px;width:25%}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [60.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [5.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"xx";padding:0 5px;width:calc(25% + 10px)}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [70.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [5.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"xx";padding:0 5px;width:25%;box-sizing:border-box}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("a", [50.0, 0.0, 10.0, 10.0]),
            ],
            &[("xx", [5.0, 8.0])],
        ),
        // A content keyword sizes the item to the pseudo-element's content.
        (
            r#"<style>.f::before{content:"xx yy";padding:0 5px;width:min-content}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 20.0]),
                ("a", [30.0, 0.0, 10.0, 20.0]),
            ],
            &[("xx ", [5.0, 8.0]), ("yy", [5.0, 18.0])],
        ),
        // A comparison function stays on the pseudo-element's box.
        (
            r#"<style>.f::before{content:"xx yy";padding:0 5px;width:min(50%,30px)}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[("f", [0.0, 0.0, 200.0, 20.0])],
            &[("xx ", [5.0, 8.0]), ("yy", [5.0, 18.0])],
        ),
        // So does a size beside percentage padding; in a column the item is
        // as wide as the container, which the padding resolves against.
        (
            r#"<style>.f::before{content:"xx";padding-top:10%;height:20px}</style><div id=f class=f style="display:flex;flex-direction:column;width:200px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 50.0]),
                ("a", [0.0, 40.0, 200.0, 10.0]),
            ],
            &[("xx", [0.0, 28.0])],
        ),
    ]);
}

#[test]
fn generated_items_take_a_border_box_flex_basis() {
    assert_rows(&[
        // The padding along the main axis adds to `flex-basis`.
        (
            r#"<style>.f::before{content:"x";flex-basis:100px;padding:0 10px;flex-shrink:0}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[("a", [120.0, 0.0, 10.0, 10.0])],
            &[("x", [10.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:30px;padding:5px 0;border-top:2px solid red}</style><div id=f class=f style="display:flex;flex-direction:column"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 52.0]),
                ("a", [0.0, 42.0, 800.0, 10.0]),
            ],
            &[("x", [0.0, 15.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:30px;padding:0 5px}</style><div id=f class=f style="display:flex;width:200px;writing-mode:vertical-lr;height:100px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 100.0]),
                ("a", [0.0, 30.0, 200.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:25%;padding:0 5px}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[("a", [60.0, 0.0, 10.0, 10.0])],
            &[("x", [5.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:25%}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[("a", [50.0, 0.0, 10.0, 10.0])],
            &[("x", [0.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:calc(10% + 5px);padding:0 5px}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[("a", [35.0, 0.0, 10.0, 10.0])],
            &[("x", [5.0, 8.0])],
        ),
        (
            r#"<style>.f::before{content:"x";flex-basis:40px;padding:0 5px;box-sizing:border-box}</style><div id=f class=f style="display:flex;width:200px"><div id=a>A</div></div>"#,
            &[("a", [40.0, 0.0, 10.0, 10.0])],
            &[("x", [5.0, 8.0])],
        ),
    ]);
}

#[test]
fn only_rendered_flex_and_grid_containers_have_generated_items() {
    assert_rows(&[
        // The item of a button's `::before` is no button of its own.
        (
            r#"<style>.f::before{content:"x"}</style><button id=f class=f style="display:flex;padding:0;border:0;font:inherit"><span id=a>A</span></button>"#,
            &[
                ("f", [0.0, 0.0, 20.0, 10.0]),
                ("a", [10.0, 0.0, 10.0, 10.0]),
            ],
            &[("x", [0.0, 8.0])],
        ),
    ]);
    // A replaced element, and a container under `display: none`, have no
    // generated content to lay out.
    for body in [
        r#"<style>.f::before{content:"x"}</style><img class=f style="display:flex;width:60px;height:40px"><div id=a>A</div>"#,
        r#"<style>.f::before{content:"x"}</style><div style="display:none"><div class=f style="display:grid">B</div></div><div id=a>A</div>"#,
    ] {
        let (_, runs) = laid_out(body);
        assert!(runs.iter().all(|(text, _)| text != "x"), "{body}: {runs:?}");
    }
}

#[test]
fn generated_items_keep_overflow_and_aspect_ratio() {
    assert_rows(&[
        // A scroll container's automatic minimum size is zero, so the item
        // shrinks below its content.
        (
            r#"<style>.f::before{content:"xxxxxxxx";overflow:hidden}</style><div id=f class=f style="display:flex;width:50px"><div id=a style="flex-shrink:0;width:30px">A</div></div>"#,
            &[("a", [20.0, 0.0, 30.0, 10.0])],
            &[("xxxxxxxx", [0.0, 8.0])],
        ),
        // The ratio transfers a width to the height, and a height to the
        // width, through the content box.
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2}</style><div id=f class=f style="display:flex;align-items:flex-start"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [40.0, 0.0, 10.0, 10.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;padding:0 5px}</style><div id=f class=f style="display:flex;align-items:flex-start"><div id=a style="height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;box-sizing:border-box;padding:0 5px}</style><div id=f class=f style="display:flex;align-items:flex-start"><div id=a style="height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [40.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";height:20px;aspect-ratio:2;padding:0 5px}</style><div id=f class=f style="display:flex;align-items:flex-start"><div id=a style="height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        // Across a column it stretches, held open by the transferred width.
        (
            r#"<style>.f::before{content:"";height:20px;aspect-ratio:2}</style><div id=f class=f style="display:flex;flex-direction:column;width:100px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 100.0, 30.0]),
                ("a", [0.0, 20.0, 100.0, 10.0]),
            ],
            &[],
        ),
        // An authored minimum larger than the transferred size holds.
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;min-height:60px}</style><div id=f class=f style="display:flex"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 60.0]),
                ("a", [40.0, 0.0, 10.0, 60.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;min-height:50%}</style><div id=f class=f style="display:flex;height:50px"><div id=a>A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 50.0]),
                ("a", [40.0, 0.0, 10.0, 50.0]),
            ],
            &[],
        ),
        // With edges in the way, the transferred size holds a stretching
        // item open and raises a smaller authored minimum.
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;padding:0 5px}</style><div id=f class=f style="display:flex"><div id=a style="width:10px;height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;padding:0 5px;min-height:60px}</style><div id=f class=f style="display:flex"><div id=a style="width:10px;height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 60.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;padding:0 5px;min-height:50%}</style><div id=f class=f style="display:flex;height:50px"><div id=a style="width:10px;height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 50.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";height:20px;aspect-ratio:2;padding:5px 0}</style><div id=f class=f style="display:flex;flex-direction:column;width:20px"><div id=a style="width:10px;height:5px">A</div></div>"#,
            &[("f", [0.0, 0.0, 20.0, 35.0]), ("a", [0.0, 30.0, 10.0, 5.0])],
            &[],
        ),
        // With both sizes stated, the ratio has nothing to give.
        (
            r#"<style>.f::before{content:"";width:40px;height:30px;aspect-ratio:2;padding:0 5px}</style><div id=f class=f style="display:flex;align-items:flex-start"><div id=a style="width:10px;height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 30.0]),
                ("a", [50.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        // Without edges, the item carries the ratio itself, so the height
        // follows the width it flexes to, stretched or not.
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;flex-grow:1}</style><div id=f class=f style="display:flex;align-items:flex-start;width:200px"><div id=a style="width:10px;height:5px;flex-shrink:0">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 95.0]),
                ("a", [190.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2;flex-grow:1}</style><div id=f class=f style="display:flex;width:200px"><div id=a style="width:10px;height:5px;flex-shrink:0">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 95.0]),
                ("a", [190.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:300px;aspect-ratio:2}</style><div id=f class=f style="display:flex;align-items:flex-start;width:200px"><div id=a style="width:10px;height:5px;flex-shrink:0">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 200.0, 95.0]),
                ("a", [190.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        (
            r#"<style>.f::before{content:"";width:40px;aspect-ratio:2}</style><div id=f class=f style="display:grid;grid-template-columns:100px 10px"><div id=a style="height:5px">A</div></div>"#,
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("a", [100.0, 0.0, 10.0, 5.0]),
            ],
            &[],
        ),
        // Without a length, the item takes the ratio itself: stretched to the
        // column's width, it is half as tall.
        (
            r#"<style>.f::before{content:"";aspect-ratio:2}</style><div id=f class=f style="display:flex;flex-direction:column;width:40px"><div id=a style="height:5px">A</div></div>"#,
            &[("f", [0.0, 0.0, 40.0, 25.0]), ("a", [0.0, 20.0, 40.0, 5.0])],
            &[],
        ),
    ]);
}
