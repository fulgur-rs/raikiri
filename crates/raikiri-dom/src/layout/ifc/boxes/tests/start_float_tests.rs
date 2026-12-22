//! A line with many left floats. Each float narrows the space of the line,
//! and the engine scans a line again when the start of its space moves, so
//! the line loop must not ask about a new space for every float.

use super::ASKED_START_CHANGES;
use crate::Document;
use crate::layout::layout_single_page;
use crate::layout::test_support::{ifc_ahem_fonts, page_box_800x600};

/// The number of times the start of the space changed, and the float nodes,
/// after laying out `count` 1px left floats followed by text in a container
/// of 400px, `before` being the text ahead of them.
fn lay_out(before: &str, count: usize) -> (usize, Vec<usize>, Document) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let root = doc.append_element(Some(body), "div", Some("display:block;width:400px"));
    doc.append_text(root, before);
    let floats: Vec<usize> = (0..count)
        .map(|_| doc.append_element(Some(root), "span", Some("float:left;width:1px;height:1px")))
        .collect();
    doc.append_text(root, "A");
    doc.set_font_collection(ifc_ahem_fonts());
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    ASKED_START_CHANGES.with(|count| count.set(0));
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    let changes = ASKED_START_CHANGES.with(|count| count.get());
    (changes, floats, doc)
}

#[test]
fn the_engine_is_not_asked_about_a_new_space_for_every_float_at_the_start_of_a_line() {
    let (few, ..) = lay_out("", 64);
    let (many, ..) = lay_out("", 256);
    // The first floats narrow the space as they are met, and the line is asked
    // for again in the narrowed space once the floats end, in each pass over
    // the paragraph: far fewer changes than floats, and the same for more.
    assert!(few < 32, "{few} changes for 64 floats");
    assert_eq!(few, many, "the changes grow with the floats");
}

#[test]
fn floats_met_in_a_held_space_sit_where_each_narrowed_space_puts_them() {
    for count in [3, 5, 6, 40] {
        let (_, floats, doc) = lay_out("", count);
        for (index, &float) in floats.iter().enumerate() {
            let location = doc.nodes[float].layout.location;
            assert_eq!(
                (location.x, location.y),
                (index as f32, 0.0),
                "float {index} of {count}"
            );
        }
    }
}

#[test]
fn floats_after_content_of_the_line_are_met_in_a_held_space_too() {
    // Content comes before the floats, so none starts the line. The start of
    // the space only moves the content, not where the line breaks, so these
    // floats are met in a held space as well.
    let (few, ..) = lay_out("B", 64);
    let (many, floats, doc) = lay_out("B", 256);
    assert!(few < 32, "{few} changes for 64 floats");
    assert_eq!(few, many, "the changes grow with the floats");
    for (index, &float) in floats.iter().enumerate() {
        let location = doc.nodes[float].layout.location;
        assert_eq!(
            (location.x, location.y),
            (index as f32, 0.0),
            "float {index}"
        );
    }
}

/// The location and size of every node after laying out `count` floats, the
/// `i`th styled `float(i)` and followed by `text(i)`, in a container styled
/// `container`, with or without holding the start of the space.
fn interleaved(
    container: &str,
    count: usize,
    float: impl Fn(usize) -> String,
    text: impl Fn(usize) -> &'static str,
    held: bool,
) -> Vec<(f32, f32, f32, f32)> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0;font:10px/10px Ahem"));
    let root = doc.append_element(Some(body), "div", Some(container));
    for i in 0..count {
        doc.append_element(Some(root), "span", Some(float(i).as_str()));
        doc.append_text(root, text(i));
    }
    doc.set_font_collection(ifc_ahem_fonts());
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    super::NO_HELD_START.with(|no| no.set(!held));
    let result = layout_single_page(&mut doc, &cascade, page_box_800x600());
    super::NO_HELD_START.with(|no| no.set(false));
    result.expect("layout");
    doc.nodes
        .iter()
        .map(|node| {
            let layout = node.layout;
            (
                layout.location.x,
                layout.location.y,
                layout.size.width,
                layout.size.height,
            )
        })
        .collect()
}

#[test]
fn holding_the_offset_of_the_space_lays_out_floats_between_text_the_same() {
    type Float = fn(usize) -> String;
    type Text = fn(usize) -> &'static str;
    let cases: [(&str, Float, Text); 9] = [
        (
            "display:block;width:400px",
            |_| "float:left;width:1px;height:1px".into(),
            |_| "x",
        ),
        (
            "display:block;width:200px",
            |i| format!("float:left;width:{}px;height:4px", 3 + i % 5),
            |i| if i % 3 == 0 { "xx yy" } else { "z" },
        ),
        (
            "display:block;width:400px",
            |i| {
                let side = if i % 2 == 0 { "left" } else { "right" };
                format!("float:{side};width:2px;height:12px")
            },
            |_| "ab ",
        ),
        (
            "display:block;width:400px;direction:rtl",
            |i| format!("float:left;width:{}px;height:3px", 1 + i % 4),
            |_| "x y",
        ),
        (
            "display:block;width:120px",
            |i| {
                let clear = if i % 10 == 9 { "clear:left;" } else { "" };
                format!("float:left;{clear}width:4px;height:6px")
            },
            |_| "xy",
        ),
        (
            "display:block;width:60px",
            |_| "float:left;width:9px;height:25px".into(),
            |_| "w ",
        ),
        (
            "display:block;width:400px;text-indent:15px",
            |i| format!("float:left;width:{}px;height:2px", 5 + i % 7),
            |_| "xxxxx ",
        ),
        // The offset places the tab stops, so a float after content is not
        // taken from a held offset.
        (
            "display:block;width:400px;white-space:pre-wrap;tab-size:3",
            |i| format!("float:left;width:{}px;height:2px", 1 + i % 3),
            |i| if i % 4 == 0 { "a\tb " } else { "c" },
        ),
        (
            "display:block;width:400px;direction:rtl",
            |i| format!("float:right;width:{}px;height:3px", 1 + i % 4),
            |_| "x y",
        ),
    ];
    for (index, (container, float, text)) in cases.into_iter().enumerate() {
        ASKED_START_CHANGES.with(|count| count.set(0));
        let held = interleaved(container, 120, float, text, true);
        let held_changes = ASKED_START_CHANGES.with(|count| count.get());
        ASKED_START_CHANGES.with(|count| count.set(0));
        let each = interleaved(container, 120, float, text, false);
        let each_changes = ASKED_START_CHANGES.with(|count| count.get());
        assert_eq!(held, each, "case {index}");
        // The offset is held on lines with more floats than are met before
        // it is, except in the narrow case, for the tabs, and for left floats
        // in rtl, which leave it where it is.
        match index {
            3 => assert_eq!(held_changes, 0, "case {index}"),
            5 | 7 => assert_eq!(held_changes, each_changes, "case {index}"),
            _ => assert!(held_changes < each_changes, "case {index}: never held"),
        }
    }
}
