//! A ruby container nested in the base of another one (CSS Ruby 1 §2.4,
//! nested ruby). The outer annotation spans all the bases of the nested
//! container, and the nested annotations keep their own level, closest to
//! the bases, as in the tabular markup that pairs the same bases with an
//! annotation container (WPT css-ruby/nested-ruby-pairing-001). Each case
//! compares the boxes of the marked spans in the nested markup with those
//! in the tabular markup.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The id and the box `(x, y, width, height)` of every element with an id
/// in `body` on the first page, in fragment order.
fn boxes(body: &str) -> Vec<(String, (f32, f32, f32, f32))> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }} rt, rtc {{ font-size: 5px }}</style>{body}"
    );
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
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    let mut boxes: Vec<_> = page
        .fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), (rect.x, rect.y, rect.width, rect.height)))
        })
        .collect();
    boxes.sort_by(|a, b| a.0.cmp(&b.0));
    boxes
}

fn assert_same_boxes(nested: &str, tabular: &str) {
    let (nested_boxes, tabular_boxes) = (boxes(nested), boxes(tabular));
    assert!(!nested_boxes.is_empty(), "no marked spans in {nested}");
    assert_eq!(nested_boxes, tabular_boxes, "{nested}\nvs\n{tabular}");
}

#[test]
#[rustfmt::skip]
fn an_outer_annotation_spans_the_bases_of_a_nested_ruby() {
    let cases: &[(&str, &str)] = &[
        // The outer annotation is wider than the bases: the columns widen,
        // and the nested annotations stay over their own bases.
        ("<p><ruby><ruby><i id=a>A</i><rt><i id=c>cc</i></rt><i id=b>B</i><rt><i id=d>dd</i></rt></ruby><rt><i id=e>eeeeeeeeeeee</i></rt></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rt><i id=d>dd</i><rtc><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>"),
        // The outer annotation is in an annotation container.
        ("<p><ruby><ruby><i id=a>A</i><rt><i id=c>cc</i></rt><i id=b>B</i><rt><i id=d>dd</i></rt></ruby><rtc id=r style='background:blue'><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rt><i id=d>dd</i><rtc id=r style='background:blue'><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>"),
        // An inter-character annotation container beside the bases.
        ("<p><ruby><ruby><i id=a>A</i><rt><i id=c>cc</i></rt><i id=b>B</i><rt><i id=d>dd</i></rt></ruby><rtc id=r style='ruby-position:inter-character;background:blue'><i id=e>ee</i></rtc></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rt><i id=d>dd</i><rtc id=r style='ruby-position:inter-character;background:blue'><i id=e>ee</i></rtc></ruby>x</p>"),
        // Formatting white space around the nested ruby is dropped.
        ("<p><ruby>\n <ruby><i id=a>A</i><rt><i id=c>cc</i></rt><i id=b>B</i><rt><i id=d>dd</i></rt></ruby>\n <rt><i id=e>eeeeeeeeeeee</i></rt></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rt><i id=d>dd</i><rtc><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>"),
        // A nested segment with two bases and one annotation over the first.
        ("<p><ruby><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i></ruby><rt><i id=e>eeeeeeeeeeee</i></rt></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rtc><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>"),
        // The nested annotations are wider than the outer one.
        ("<p><ruby><ruby><i id=a>A</i><rt><i id=c>cccccccc</i></rt><i id=b>B</i><rt><i id=d>dddddddd</i></rt></ruby><rt><i id=e>e</i></rt></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cccccccc</i><rt><i id=d>dddddddd</i><rtc><i id=e>e</i></rtc></ruby>x</p>"),
        // The outer annotation goes under the bases.
        ("<p><ruby style='ruby-position:under'><ruby style='ruby-position:over'><i id=a>A</i><rt><i id=c>cc</i></rt><i id=b>B</i><rt><i id=d>dd</i></rt></ruby><rt><i id=e>eeeeeeeeeeee</i></rt></ruby>x</p>",
         "<p><ruby><rb><i id=a>A</i><rb><i id=b>B</i><rt><i id=c>cc</i><rt><i id=d>dd</i><rtc style='ruby-position:under'><i id=e>eeeeeeeeeeee</i></rtc></ruby>x</p>"),
        // Text before and after the ruby in the same line.
        ("<p>xx<ruby><ruby><i id=a>AA</i><rt><i id=c>c</i></rt><i id=b>B</i><rt><i id=d>d</i></rt></ruby><rt><i id=e>eeeeeeeeeeee</i></rt></ruby><i id=f>y</i></p>",
         "<p>xx<ruby><rb><i id=a>AA</i><rb><i id=b>B</i><rt><i id=c>c</i><rt><i id=d>d</i><rtc><i id=e>eeeeeeeeeeee</i></rtc></ruby><i id=f>y</i></p>"),
    ];
    for (nested, tabular) in cases {
        assert_same_boxes(nested, tabular);
    }
}

#[test]
fn a_nested_ruby_with_white_space_between_its_segments_stays_one_base() {
    // White space between the nested segments is not a column of the outer
    // segment: the nested ruby stays one base, and the outer annotation is
    // centred over all of it.
    let boxes = boxes(
        "<p><ruby><ruby><i id=a>A</i><rt>c</rt> <i id=b>B</i><rt>d</rt></ruby>\
         <rt><i id=e>eeee</i></rt></ruby></p>",
    );
    let find = |id: &str| boxes.iter().find(|(name, _)| name == id).expect(id).1;
    let (a, b, e) = (find("a"), find("b"), find("e"));
    let bases_centre = (a.0 + b.0 + b.2) / 2.0;
    assert_eq!(e.0 + e.2 / 2.0, bases_centre, "{boxes:?}");
}

#[test]
fn a_nested_ruby_with_a_box_of_its_own_stays_one_base() {
    // The nested ruby's padding and border are part of the one base, so the
    // outer annotation is centred over its whole box, and the box keeps its
    // place under a relative offset.
    for style in [
        "padding-left:20px;border:1px solid",
        "position:relative;left:7px",
    ] {
        let boxes = boxes(&format!(
            "<p><ruby><ruby id=n style='{style}'><i id=a>A</i><rt>c</rt><i id=b>B</i><rt>d</rt></ruby>\
             <rt><i id=e>eeeeeeeeeeee</i></rt></ruby></p>"
        ));
        let find = |id: &str| boxes.iter().find(|(name, _)| name == id).expect(id).1;
        let (n, e) = (find("n"), find("e"));
        assert_eq!(e.0 + e.2 / 2.0, n.0 + n.2 / 2.0, "{style}: {boxes:?}");
    }
}
