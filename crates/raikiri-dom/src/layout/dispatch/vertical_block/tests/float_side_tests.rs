use super::layout;
use crate::Document;
use crate::layout::layout_single_page;
use crate::layout::test_support::{absolute_rect, ifc_ahem_fonts, page_box_800x600, with_ahem};

/// The tops of the children of a `sideways-lr` container of blocks styled
/// `container_css` with the children `children`, from the top of the
/// container's border box.
fn tops(container_css: &str, children: &[&str]) -> Vec<f32> {
    let rects = layout(
        &format!("writing-mode:sideways-lr;height:60px;{container_css}"),
        children,
    );
    rects[1..].iter().map(|rect| rect.1 - rects[0].1).collect()
}

#[test]
fn sideways_lr_floats_go_to_the_line_left_bottom_of_a_container_of_blocks() {
    // Chromium's tops of a 30x20 float and of a 10x20 `flow-root` child with
    // `margin-top:3px;margin-bottom:7px` beside it, in a 60px tall
    // `sideways-lr` container of blocks with 20px of padding on one side.
    let child = "display:flow-root;width:10px;height:20px;margin-top:3px;margin-bottom:7px";
    for (container, float, expected) in [
        ("padding-top:20px", "left", [60.0, 40.0]),
        ("padding-top:20px", "right", [20.0, 53.0]),
        ("padding-bottom:20px", "left", [40.0, 20.0]),
        ("padding-bottom:20px", "right", [0.0, 33.0]),
        ("padding-top:20px;direction:rtl", "left", [60.0, 23.0]),
        ("padding-top:20px;direction:rtl", "right", [20.0, 40.0]),
    ] {
        let float_css = format!("float:{float};width:30px;height:20px");
        assert_eq!(
            tops(container, &[&float_css, child]),
            expected,
            "{container} {float}"
        );
    }
}

#[test]
fn sideways_lr_clearance_takes_the_line_left_floats_at_the_bottom() {
    // Chromium's left edge and top of a 10x10 block with `clear` after a
    // 30x20 left float and a 20x15 right float in an 80px tall `sideways-lr`
    // container of blocks with 9px of top padding.
    for (direction, clear, expected) in [
        ("ltr", "left", (30.0, 79.0)),
        ("ltr", "right", (20.0, 79.0)),
        ("rtl", "left", (30.0, 9.0)),
        ("rtl", "right", (20.0, 9.0)),
    ] {
        let rects = layout(
            &format!("writing-mode:sideways-lr;direction:{direction};height:80px;padding-top:9px"),
            &[
                "float:left;width:30px;height:20px",
                "float:right;width:20px;height:15px",
                &format!("width:10px;height:10px;clear:{clear}"),
            ],
        );
        let (container, left, cleared) = (rects[0], rects[1], rects[3]);
        // The left float sits at the bottom, so the block clears the float
        // on its own side only when `clear` is swapped along with `float`.
        assert_eq!(left.1 - container.1, 69.0, "{direction} {clear}");
        assert_eq!(
            (cleared.0 - container.0, cleared.1 - container.1),
            expected,
            "{direction} {clear}"
        );
    }
}

#[test]
fn sideways_lr_floats_with_clear_stack_away_from_the_bottom() {
    // Chromium's tops of three left floats, the last with `clear:left`, and
    // of a `flow-root` child after them, in an 80px tall `sideways-lr`
    // container of blocks with 9px of top padding.
    let rects = layout(
        "writing-mode:sideways-lr;height:80px;padding-top:9px",
        &[
            "float:left;width:10px;height:20px",
            "float:left;width:12px;height:20px",
            "float:left;width:14px;height:20px;clear:left",
            "display:flow-root;width:10px;height:10px;margin-bottom:6px",
        ],
    );
    let placed: Vec<_> = rects[1..]
        .iter()
        .map(|rect| (rect.0 - rects[0].0, rect.1 - rects[0].1))
        .collect();
    assert_eq!(
        placed,
        [(0.0, 69.0), (0.0, 49.0), (12.0, 69.0), (0.0, 39.0)]
    );
}

#[test]
fn sideways_lr_lines_after_a_float_of_the_container_of_blocks_go_beside_it() {
    // Chromium's top of a 10x10 inline-block in a paragraph after a 30x20
    // float, in a 60px tall `sideways-lr` flow root: the paragraph's lines
    // share the float context its container of blocks put the float in.
    for (direction, float, expected) in [
        ("ltr", "left", (40.0, 30.0)),
        ("ltr", "right", (0.0, 50.0)),
        ("rtl", "left", (40.0, 0.0)),
        ("rtl", "right", (0.0, 20.0)),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block;margin:0"));
        let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
        let root = doc.append_element(
            Some(body),
            "div",
            Some(&format!(
                "display:flow-root;writing-mode:sideways-lr;direction:{direction};\
                 width:100px;height:60px;font:10px/10px Ahem"
            )),
        );
        let floated = doc.append_element(
            Some(root),
            "div",
            Some(&format!(
                "display:block;float:{float};width:30px;height:20px"
            )),
        );
        let paragraph = doc.append_element(Some(root), "p", Some("display:block;margin:0"));
        let atomic = doc.append_element(
            Some(paragraph),
            "span",
            Some("display:inline-block;width:10px;height:10px"),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
        assert_eq!(
            (
                absolute_rect(&doc, floated).1,
                absolute_rect(&doc, atomic).1
            ),
            expected,
            "{direction} {float}"
        );
    }
}
