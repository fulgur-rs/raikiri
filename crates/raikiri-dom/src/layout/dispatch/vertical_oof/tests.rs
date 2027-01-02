use crate::Document;
use crate::layout::layout_single_page;
use crate::layout::protocol::{
    AvailableSpace, LayoutInput, NodeId, RequestedAxis, RunMode, SizingMode,
};
use crate::layout::test_support::{absolute_rect, ifc_ahem_fonts, page_box_800x600, with_ahem};
use raikiri_layout_geometry::{Line, Size};

/// Rects of a column of two Ahem paragraphs in a positioned container under
/// a root with `root_css`. `column_css` styles the column.
fn column_rects(root_css: &str, column_css: &str) -> Vec<(f32, f32, f32, f32)> {
    let mut doc = Document::new();
    let html = doc.append_element(
        Some(0),
        "html",
        Some(format!("display:block;{root_css}").as_str()),
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;position:relative"),
    );
    let column = doc.append_element(
        Some(container),
        "div",
        Some(format!("display:block;{column_css}").as_str()),
    );
    let mut paragraphs = Vec::new();
    for text in ["aa bb", "cc dd"] {
        let paragraph = doc.append_element(Some(column), "div", Some("display:block"));
        doc.append_text(paragraph, text);
        paragraphs.push(paragraph);
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    std::iter::once(column)
        .chain(paragraphs)
        .map(|node| absolute_rect(&doc, node))
        .collect()
}

#[test]
fn vertical_rl_absolute_box_shrinks_to_its_containing_block_inline_size() {
    let in_flow = column_rects("writing-mode:vertical-rl", "");
    let absolute = column_rects("writing-mode:vertical-rl", "position:absolute");
    // In flow, the box fills the 600px inline size of the root. Out of
    // flow, it shrinks to fit: each paragraph keeps "aa bb" on one 50px
    // line instead of breaking at min-content, and the box sits on the
    // block-start (right) edge.
    assert_eq!(in_flow[0], (780.0, 0.0, 20.0, 600.0));
    assert_eq!(
        absolute,
        [
            (780.0, 0.0, 20.0, 50.0),
            (790.0, 0.0, 10.0, 50.0),
            (780.0, 0.0, 10.0, 50.0)
        ]
    );
}

#[test]
fn vertical_lr_absolute_box_starts_at_the_left_edge() {
    let in_flow = column_rects("writing-mode:vertical-lr", "");
    let absolute = column_rects("writing-mode:vertical-lr", "position:absolute");
    assert_eq!(in_flow[0], (0.0, 0.0, 20.0, 600.0));
    assert_eq!(
        absolute,
        [
            (0.0, 0.0, 20.0, 50.0),
            (0.0, 0.0, 10.0, 50.0),
            (10.0, 0.0, 10.0, 50.0)
        ]
    );
}

#[test]
fn vertical_absolute_box_keeps_authored_physical_offsets() {
    let rects = column_rects(
        "writing-mode:vertical-rl",
        "position:absolute;left:10px;top:30px",
    );
    // The containing block holds no in-flow content, so it is a zero-wide
    // box on the right edge of the 800px root.
    assert_eq!(rects[0], (810.0, 30.0, 20.0, 50.0));
}

#[test]
fn horizontal_absolute_box_is_unchanged() {
    let rects = column_rects("", "position:absolute");
    assert_eq!(rects[0], (0.0, 0.0, 50.0, 20.0));
}

#[test]
fn vertical_absolute_box_without_inline_content_starts_at_the_block_start_edge() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let parent = doc.append_element(
        Some(body),
        "div",
        Some("display:block;writing-mode:vertical-rl;width:30px;height:35px;position:relative"),
    );
    let absolute = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;position:absolute;width:15px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    // The static position is on the block-start edge, the right one.
    assert_eq!(absolute_rect(&doc, absolute), (15.0, 0.0, 15.0, 20.0));
}

#[test]
fn sideways_absolute_text_uses_the_vertical_block_start_edge() {
    // `sideways-lr` starts its inline axis at the bottom.
    for (mode, expected) in [("sideways-rl", (15.0, 0.0)), ("sideways-lr", (0.0, 15.0))] {
        let mut doc = Document::new();
        let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
        let parent = doc.append_element(Some(body), "div", Some(format!("display:block;position:relative;writing-mode:{mode};width:30px;height:35px;font:10px Ahem")));
        let child = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;position:absolute;width:15px;height:20px"),
        );
        doc.append_text(child, "x");
        doc.mark_in_document_flags();
        let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
        assert_eq!(
            absolute_rect(&doc, child),
            (expected.0, expected.1, 15.0, 20.0)
        );
    }
}

#[test]
fn only_an_absolute_child_of_the_vertical_containing_block_gets_its_inline_size() {
    let mut doc = Document::new();
    let container = doc.append_element(Some(0), "div", None::<&str>);
    let absolute = doc.append_element(
        Some(container),
        "div",
        Some("display:flex;box-sizing:border-box;position:absolute"),
    );
    let in_flow = doc.append_element(Some(container), "div", None::<&str>);
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &session_cascade);
    session
        .context
        .vertical_oof_containing_blocks
        .push((container, 120.0));
    let inputs = LayoutInput::HIDDEN;
    let resolved = super::absolute_child_inputs(&session, absolute, inputs);
    assert_eq!(resolved.parent_size.height, Some(120.0));
    assert_eq!(
        resolved.available_space.height,
        AvailableSpace::Definite(120.0)
    );
    let unchanged = super::absolute_child_inputs(&session, in_flow, inputs);
    assert_eq!(unchanged.parent_size.height, inputs.parent_size.height);
}

#[test]
fn an_absolute_child_with_both_block_insets_keeps_its_inputs() {
    let mut doc = Document::new();
    let container = doc.append_element(Some(0), "div", None::<&str>);
    let absolute = doc.append_element(
        Some(container),
        "div",
        Some("display:block;position:absolute;top:0;bottom:0"),
    );
    let cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    session
        .context
        .vertical_oof_containing_blocks
        .push((container, 120.0));

    // Both insets fix the physical height, so the inline size of the
    // containing block does not take part.
    assert_eq!(
        super::absolute_child_inputs(&session, absolute, LayoutInput::HIDDEN),
        LayoutInput::HIDDEN
    );
}

/// The multicol style of a container with two columns.
fn two_columns() -> crate::fragment::MulticolStyle {
    crate::fragment::MulticolStyle {
        rtl: false,
        count: Some(2),
        width: None,
        column_fill: raikiri_style::property::ColumnFillValue::Balance,
        gap: 0.0,
        gap_percent: None,
        height_definite: true,
        horizontal: true,
        orphans: 2,
        widows: 2,
        rows: crate::fragment::ColumnRows::default(),
    }
}

/// `containing_block_inline_size` of a `vertical-rl` block inside a multicol
/// container, styled with `container_css` and holding an absolutely
/// positioned child, laid out in a space of `height` physical height.
fn inline_size_in(container_css: &str, height: AvailableSpace) -> Option<f32> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let container = doc.append_element(
        Some(html),
        "div",
        Some(format!(
            "display:block;position:relative;writing-mode:vertical-rl;{container_css}"
        )),
    );
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;position:absolute"),
    );
    doc.mark_in_document_flags();
    let cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    session.nodes.set_multicol_style(html, Some(two_columns()));
    // A vertical block in the flow of a multicol container runs on
    // horizontal axes, as in a vertical multicol container.
    session.nodes[container].multicol_flow = true;
    let inputs = LayoutInput {
        available_space: Size {
            width: AvailableSpace::Definite(300.0),
            height,
        },
        ..LayoutInput::HIDDEN
    };
    super::containing_block_inline_size(&session, container, &inputs)
}

#[test]
fn the_inline_size_of_a_containing_block_needs_a_definite_space() {
    assert_eq!(
        inline_size_in("", AvailableSpace::Definite(200.0)),
        Some(200.0)
    );
    assert_eq!(inline_size_in("", AvailableSpace::MaxContent), None);
    assert_eq!(inline_size_in("", AvailableSpace::MinContent), None);
}

#[test]
fn a_containing_block_with_a_definite_height_needs_no_inline_size() {
    assert_eq!(
        inline_size_in("height:120px", AvailableSpace::Definite(200.0)),
        None
    );
}

#[test]
fn the_inline_size_of_a_containing_block_is_what_its_margins_leave() {
    let space = AvailableSpace::Definite(200.0);
    assert_eq!(inline_size_in("margin:10px 0", space), Some(180.0));
    // An auto margin counts as zero.
    assert_eq!(
        inline_size_in("margin-top:auto;margin-bottom:10px", space),
        Some(190.0)
    );
    assert_eq!(inline_size_in("margin:150px 0", space), Some(0.0));
}

#[test]
fn the_inline_size_of_a_containing_block_follows_its_height_limits() {
    let space = AvailableSpace::Definite(200.0);
    assert_eq!(inline_size_in("max-height:50px", space), Some(50.0));
    assert_eq!(inline_size_in("min-height:300px", space), Some(300.0));
    assert_eq!(
        inline_size_in("max-height:250px;min-height:120px", space),
        Some(200.0)
    );
}

#[test]
fn automatic_vertical_containing_block_measurement_restores_its_stack_entry() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let container = doc.append_element(
        Some(html),
        "div",
        Some("display:block;position:relative;writing-mode:vertical-rl"),
    );
    let absolute = doc.append_element(
        Some(container),
        "div",
        Some("display:block;position:absolute;writing-mode:vertical-rl;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    doc.append_text(absolute, "aa bb cc dd ee ff gg hh ii jj kk ll");
    doc.mark_in_document_flags();
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    // Model the vertical block as a box in the flow of a multicol container,
    // which runs on horizontal axes, as in a vertical multicol container.
    session.nodes.set_multicol_style(html, Some(two_columns()));
    session.nodes[container].multicol_flow = true;
    assert_eq!(
        session.nodes[container].formatting_context,
        crate::node::FormattingContext::Block
    );
    assert_eq!(
        session.nodes[absolute].formatting_context,
        crate::node::FormattingContext::Inline
    );
    assert_eq!(
        session.nodes[absolute].ifc.as_ref().unwrap().writing_mode,
        shodo::geometry::WritingMode::VerticalRl
    );
    let inputs = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::ContentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: Some(100.0),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(300.0),
            height: Some(200.0),
        },
        available_space: Size {
            width: AvailableSpace::Definite(300.0),
            height: AvailableSpace::Definite(200.0),
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    assert_eq!(
        super::containing_block_inline_size(&session, container, &inputs),
        Some(200.0)
    );
    session.compute_child_layout_with_block_ctx(NodeId::from(container), inputs, None);

    assert_eq!(session.nodes[absolute].layout.size.height, 200.0);
    assert!(session.context.vertical_oof_containing_blocks.is_empty());
}

/// A document laid out with a 50px square absolutely positioned child styled
/// with `child_css`, in a 100px square positioned container styled with
/// `container_css`, at the origin of the page. Returns the document, the
/// container and the child.
fn aligned_document(container_css: &str, child_css: &str) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:block;position:relative;width:100px;height:100px;{container_css}"
        )),
    );
    let child = doc.append_element(
        Some(container),
        "div",
        Some(format!(
            "display:block;position:absolute;width:50px;height:50px;{child_css}"
        )),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    (doc, container, child)
}

/// The page rect of the child of [`aligned_document`].
fn aligned_rect(container_css: &str, child_css: &str) -> (f32, f32, f32, f32) {
    let (doc, _, child) = aligned_document(container_css, child_css);
    absolute_rect(&doc, child)
}

#[test]
fn align_self_places_the_box_along_the_block_axis_of_vertical_rl() {
    // The block axis runs from right to left, so `start` is the right edge.
    for (alignment, x) in [
        ("start", 50.0),
        ("flex-start", 50.0),
        ("end", 0.0),
        ("flex-end", 0.0),
        ("center", 25.0),
        ("normal", 50.0),
    ] {
        let rect = aligned_rect(
            "writing-mode:vertical-rl",
            &format!("left:0;right:0;align-self:{alignment}"),
        );
        assert_eq!((rect.0, rect.2), (x, 50.0), "align-self:{alignment}");
    }
}

#[test]
fn align_self_places_the_box_along_the_block_axis_of_vertical_lr() {
    for (alignment, x) in [
        ("start", 0.0),
        ("end", 50.0),
        ("center", 25.0),
        ("normal", 0.0),
    ] {
        let rect = aligned_rect(
            "writing-mode:vertical-lr",
            &format!("left:0;right:0;align-self:{alignment}"),
        );
        assert_eq!(rect.0, x, "align-self:{alignment}");
    }
}

#[test]
fn justify_self_places_the_box_along_the_inline_axis() {
    for (alignment, y) in [("start", 0.0), ("end", 50.0), ("center", 25.0)] {
        let rect = aligned_rect(
            "writing-mode:vertical-rl",
            &format!("top:0;bottom:0;justify-self:{alignment}"),
        );
        assert_eq!((rect.1, rect.3), (y, 50.0), "justify-self:{alignment}");
    }
    // `align-self` belongs to the other axis.
    let rect = aligned_rect(
        "writing-mode:vertical-rl",
        "top:0;bottom:0;justify-self:start;align-self:end",
    );
    assert_eq!(rect.1, 0.0);
}

#[test]
fn each_axis_takes_its_own_property() {
    let rect = aligned_rect(
        "writing-mode:vertical-rl",
        "left:0;right:0;top:0;bottom:0;justify-self:start;align-self:end",
    );
    assert_eq!((rect.0, rect.1), (0.0, 0.0));
    let rect = aligned_rect(
        "writing-mode:vertical-rl",
        "left:0;right:0;top:0;bottom:0;justify-self:end;align-self:start",
    );
    assert_eq!((rect.0, rect.1), (50.0, 50.0));
}

#[test]
fn the_inline_axis_starts_at_the_bottom_for_sideways_lr_and_rtl() {
    for (container_css, y) in [
        ("writing-mode:sideways-lr", 50.0),
        ("writing-mode:sideways-lr;direction:rtl", 0.0),
        ("writing-mode:vertical-rl;direction:rtl", 50.0),
        ("writing-mode:vertical-lr", 0.0),
    ] {
        let rect = aligned_rect(container_css, "top:0;bottom:0;justify-self:start");
        assert_eq!(rect.1, y, "{container_css}");
    }
}

#[test]
fn a_sized_box_with_normal_alignment_sits_at_the_block_start_edge() {
    let rect = |container_css: &str| aligned_rect(container_css, "left:0;right:0");
    assert_eq!(rect("writing-mode:vertical-rl").0, 50.0);
    assert_eq!(rect("writing-mode:vertical-lr").0, 0.0);
    // `horizontal-tb` is left to Taffy, whose inline axis starts at the left.
    assert_eq!(rect("").0, 0.0);
}

#[test]
fn over_constrained_insets_drop_the_block_end_inset() {
    let child_css = "left:60px;right:60px;width:20px";
    // The right inset is the block-start one in `vertical-rl`.
    assert_eq!(aligned_rect("writing-mode:vertical-rl", child_css).0, 20.0);
    assert_eq!(aligned_rect("writing-mode:vertical-lr", child_css).0, 60.0);
}

#[test]
fn last_baseline_aligns_to_the_end_edge_of_the_containing_block() {
    // An absolutely positioned box takes no part in baseline alignment: `last
    // baseline` aligns it to the end of the containing block, the left edge of
    // `vertical-rl`.
    let rect = |child_css: &str| aligned_rect("writing-mode:vertical-rl", child_css).0;
    assert_eq!(rect("left:0;right:0;align-self:last baseline"), 0.0);
    // A horizontal box takes the same end, not its own (Chromium: 0).
    assert_eq!(
        rect("writing-mode:horizontal-tb;left:0;right:0;align-self:last baseline"),
        0.0
    );
}

#[test]
fn baseline_falls_back_to_safe_start_when_the_box_overflows_the_inset_area() {
    // The box fits the containing block but not the inset-modified one. `start`
    // keeps the default overflow alignment, which pulls the box back inside the
    // containing block; the `safe start` fallback of `baseline` stays at the
    // inset.
    let rect = |container_css: &str, child_css: &str| aligned_rect(container_css, child_css).0;
    assert_eq!(
        rect(
            "writing-mode:vertical-lr",
            "left:70px;right:0;align-self:start"
        ),
        50.0
    );
    assert_eq!(
        rect(
            "writing-mode:vertical-lr",
            "left:70px;right:0;align-self:baseline"
        ),
        70.0
    );
    assert_eq!(
        rect(
            "writing-mode:horizontal-tb",
            "left:70px;right:0;justify-self:start"
        ),
        50.0
    );
    assert_eq!(
        rect(
            "writing-mode:horizontal-tb",
            "left:70px;right:0;justify-self:baseline"
        ),
        70.0
    );
}

#[test]
fn auto_margins_take_the_free_space_before_alignment_does() {
    let rect = aligned_rect(
        "writing-mode:vertical-rl",
        "left:0;right:0;margin-left:auto;margin-right:auto;align-self:start",
    );
    assert_eq!(rect.0, 25.0);
}

#[test]
fn an_axis_with_an_auto_inset_keeps_the_static_position() {
    let rect = aligned_rect("writing-mode:vertical-rl", "left:0;align-self:end");
    assert_eq!(rect.0, 0.0);
    let rect = aligned_rect("writing-mode:vertical-rl", "right:0;align-self:start");
    assert_eq!(rect.0, 50.0);
}

#[test]
fn an_overflowing_box_keeps_the_block_start_edge() {
    let rect = |container_css: &str, alignment: &str| {
        aligned_rect(
            container_css,
            &format!("left:0;right:0;width:150px;align-self:{alignment}"),
        )
        .0
    };
    let vertical_rl = "writing-mode:vertical-rl";
    let vertical_lr = "writing-mode:vertical-lr";
    // The 150px box does not fit the 100px containing block: it hangs over
    // the block-end edge.
    assert_eq!(rect(vertical_rl, "end"), -50.0);
    assert_eq!(rect(vertical_lr, "end"), 0.0);
    // `last baseline` aligns as `end`.
    assert_eq!(rect(vertical_rl, "last baseline"), -50.0);
    assert_eq!(rect(vertical_lr, "last baseline"), 0.0);
    // A scroll container may scroll in the direction of the overflow.
    assert_eq!(
        rect("writing-mode:vertical-rl;overflow:hidden", "end"),
        -50.0
    );
    assert_eq!(rect("writing-mode:vertical-lr;overflow:hidden", "end"), 0.0);
}

#[test]
fn the_overflow_of_a_moved_box_is_that_of_its_new_position() {
    // The 150px box does not fit the 100px container, so it hangs over the
    // block-end edge: the left edge of `vertical-rl`, where Taffy aligned the
    // box to the left edge and let it overflow to the right.
    let overflow = |container_css: &str, child_css: &str| {
        let (doc, container, _) = aligned_document(container_css, child_css);
        let rect = doc.nodes[container].layout.scrollable_overflow_rect;
        (rect.left, rect.right, rect.top, rect.bottom)
    };
    let wide = "left:0;right:0;width:150px;align-self:end";
    assert_eq!(
        overflow("writing-mode:vertical-rl", wide),
        (-50.0, 100.0, 0.0, 50.0)
    );
    // In `vertical-lr` the box stays where Taffy put it.
    assert_eq!(
        overflow("writing-mode:vertical-lr", wide),
        (0.0, 150.0, 0.0, 50.0)
    );
    // The inline axis of a `direction: rtl` box ends at the top. The direction
    // reverses the vertical axis only: the box stays at the left edge and its
    // overflow is measured from the left, as without the direction.
    assert_eq!(
        overflow(
            "writing-mode:vertical-lr;direction:rtl",
            "top:0;bottom:0;height:150px;justify-self:end"
        ),
        (0.0, 50.0, -50.0, 100.0)
    );
}

#[test]
fn the_overflow_of_a_box_moved_in_a_container_with_lines_is_that_of_its_new_position() {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:relative;writing-mode:vertical-rl;width:100px;height:100px;font:10px Ahem"),
    );
    doc.append_text(container, "x");
    let child = doc.append_element(
        Some(container),
        "div",
        Some(
            "display:block;position:absolute;width:150px;height:50px;left:0;right:0;align-self:end",
        ),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    assert_eq!(absolute_rect(&doc, child).0, -50.0);
    let rect = doc.nodes[container].layout.scrollable_overflow_rect;
    assert_eq!((rect.left, rect.right), (-50.0, 100.0));
}

#[test]
fn a_box_wider_than_its_inset_modified_block_stays_inside_the_containing_block() {
    let rect = |alignment: &str| {
        aligned_rect(
            "writing-mode:vertical-lr",
            &format!("left:25px;right:25px;width:60px;align-self:{alignment}"),
        )
        .0
    };
    // The inset-modified block is 50px wide, the box 60px.
    assert_eq!(rect("start"), 25.0);
    assert_eq!(rect("end"), 15.0);
    assert_eq!(rect("center"), 20.0);
}

#[test]
fn a_box_hoisted_from_a_descendant_is_aligned_in_its_containing_block() {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:relative;width:100px;height:100px;writing-mode:vertical-rl"),
    );
    let block = doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:75px;height:50px"),
    );
    let child = doc.append_element(
        Some(block),
        "div",
        Some("display:block;position:absolute;width:50px;height:50px;left:0;right:0;align-self:start"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    assert_eq!(absolute_rect(&doc, child).0, 50.0);
}

#[test]
fn percentage_insets_resolve_against_the_positioning_area() {
    let rect = |child_css: &str| aligned_rect("writing-mode:vertical-rl", child_css);
    // 10% of the 100px area leaves 10px on either side.
    assert_eq!(rect("left:10%;right:10%;width:20px;align-self:end").0, 10.0);
    assert_eq!(
        rect("left:10%;right:10%;width:20px;align-self:start").0,
        70.0
    );
    assert_eq!(
        rect("top:10%;bottom:10%;height:20px;justify-self:end").1,
        70.0
    );
}

#[test]
fn the_lines_of_a_vertical_container_do_not_change_how_its_boxes_are_aligned() {
    for (mode, expected) in [("vertical-rl", (50.0, 50.0)), ("vertical-lr", (0.0, 50.0))] {
        let mut doc = Document::new();
        let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
        let container = doc.append_element(
            Some(body),
            "div",
            Some(format!(
                "display:block;position:relative;writing-mode:{mode};width:100px;height:100px;font:10px Ahem"
            )),
        );
        doc.append_text(container, "x");
        let child = doc.append_element(
            Some(container),
            "div",
            Some("display:block;position:absolute;width:50px;height:50px;left:0;right:0;top:0;bottom:0;align-self:start;justify-self:end"),
        );
        doc.mark_in_document_flags();
        let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
        let rect = absolute_rect(&doc, child);
        // `align-self` places the box along the block axis, `justify-self` along
        // the inline axis, which ends at the bottom.
        assert_eq!((rect.0, rect.1), expected, "{mode}");
    }
}

/// The page rect of the child of [`aligned_document`] sized by its content and
/// insets: no `width` or `height`, and nothing inside to give it any.
fn sized_rect(container_css: &str, child_css: &str) -> (f32, f32, f32, f32) {
    aligned_rect(
        container_css,
        &format!("width:auto;height:auto;{child_css}"),
    )
}

#[test]
fn align_self_decides_whether_the_width_between_both_insets_is_stretched() {
    // The physical horizontal axis of a vertical container is its block axis,
    // so `align-self` decides there: only `normal` and `stretch` fill the area
    // between the insets, and the others fit the (empty) content.
    for container_css in ["writing-mode:vertical-rl", "writing-mode:vertical-lr"] {
        for (alignment, width) in [
            ("normal", 100.0),
            ("stretch", 100.0),
            ("start", 0.0),
            ("end", 0.0),
            ("center", 0.0),
            ("flex-end", 0.0),
        ] {
            let rect = sized_rect(
                container_css,
                &format!("left:0;right:0;align-self:{alignment}"),
            );
            assert_eq!(rect.2, width, "{container_css};align-self:{alignment}");
        }
        // `justify-self` belongs to the other axis.
        for alignment in ["start", "end", "center"] {
            let rect = sized_rect(
                container_css,
                &format!("left:0;right:0;justify-self:{alignment}"),
            );
            assert_eq!(rect.2, 100.0, "{container_css};justify-self:{alignment}");
        }
    }
}

#[test]
fn justify_self_decides_whether_the_height_between_both_insets_is_stretched() {
    for container_css in [
        "writing-mode:vertical-rl",
        "writing-mode:vertical-rl;direction:rtl",
        "writing-mode:sideways-lr",
    ] {
        for (alignment, height) in [
            ("normal", 100.0),
            ("stretch", 100.0),
            ("start", 0.0),
            ("end", 0.0),
            ("center", 0.0),
            ("flex-end", 0.0),
        ] {
            let rect = sized_rect(
                container_css,
                &format!("top:0;bottom:0;justify-self:{alignment}"),
            );
            assert_eq!(rect.3, height, "{container_css};justify-self:{alignment}");
        }
        for alignment in ["start", "end", "center"] {
            let rect = sized_rect(
                container_css,
                &format!("top:0;bottom:0;align-self:{alignment}"),
            );
            assert_eq!(rect.3, 100.0, "{container_css};align-self:{alignment}");
        }
    }
}

#[test]
fn a_fitted_box_is_placed_by_its_alignment_in_the_vertical_container() {
    // The inline axis runs from top to bottom in `vertical-rl`, and from
    // bottom to top under `direction: rtl`.
    for (container_css, alignment, y) in [
        ("writing-mode:vertical-rl", "start", 0.0),
        ("writing-mode:vertical-rl", "center", 50.0),
        ("writing-mode:vertical-rl", "end", 100.0),
        ("writing-mode:vertical-rl;direction:rtl", "start", 100.0),
        ("writing-mode:vertical-rl;direction:rtl", "center", 50.0),
        ("writing-mode:vertical-rl;direction:rtl", "end", 0.0),
    ] {
        let rect = sized_rect(
            container_css,
            &format!("top:0;bottom:0;justify-self:{alignment}"),
        );
        assert_eq!((rect.1, rect.3), (y, 0.0), "{container_css};{alignment}");
    }
    // The block axis runs from right to left in `vertical-rl`.
    for (alignment, x) in [("start", 100.0), ("center", 50.0), ("end", 0.0)] {
        let rect = sized_rect(
            "writing-mode:vertical-rl",
            &format!("left:0;right:0;align-self:{alignment}"),
        );
        assert_eq!((rect.0, rect.2), (x, 0.0), "align-self:{alignment}");
    }
}

#[test]
fn a_horizontal_container_keeps_its_alignment_axes() {
    // `justify-self` decides the width and `align-self` the height there.
    let rect = sized_rect("", "left:0;right:0;align-self:start");
    assert_eq!(rect.2, 100.0);
    let rect = sized_rect("", "left:0;right:0;justify-self:start");
    assert_eq!(rect.2, 0.0);
    let rect = sized_rect("", "top:0;bottom:0;justify-self:start");
    assert_eq!(rect.3, 100.0);
    let rect = sized_rect("", "top:0;bottom:0;align-self:start");
    assert_eq!(rect.3, 0.0);
}

#[test]
fn a_horizontal_box_in_a_vertical_container_is_the_container_of_its_own_children() {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:relative;width:100px;height:100px;writing-mode:vertical-rl"),
    );
    // A horizontal box between the insets of the vertical container, whose own
    // child is aligned along the axes of its writing mode.
    let horizontal = doc.append_element(
        Some(container),
        "div",
        Some(
            "display:block;position:absolute;left:0;top:0;width:80px;height:80px;\
             writing-mode:horizontal-tb",
        ),
    );
    let inner = doc.append_element(
        Some(horizontal),
        "div",
        Some("display:block;position:absolute;left:0;right:0;top:0;width:auto;justify-self:start"),
    );
    // The next child of the vertical container is still aligned by its axes.
    let sibling = doc.append_element(
        Some(container),
        "div",
        Some(
            "display:block;position:absolute;left:0;right:0;top:0;width:auto;height:10px;\
             align-self:start",
        ),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    // `justify-self: start` fits the width in the horizontal box, `align-self:
    // start` in the vertical container.
    assert_eq!(absolute_rect(&doc, inner).2, 0.0);
    assert_eq!(absolute_rect(&doc, sibling).2, 0.0);
}

/// The page rect of an absolutely or fixed positioned child styled
/// `child_css` of a body without a positioned ancestor, under a root styled
/// `root_css`: the initial containing block holds it.
fn root_rect(root_css: &str, position: &str, child_css: &str) -> (f32, f32, f32, f32) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some(format!("display:block;{root_css}")));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let child = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:block;position:{position};width:auto;height:auto;{child_css}"
        )),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    absolute_rect(&doc, child)
}

#[test]
fn the_initial_containing_block_takes_the_alignment_axes_of_the_root_element() {
    for position in ["absolute", "fixed"] {
        let vertical = "writing-mode:vertical-rl";
        // The page area is 800x600. `align-self` decides the width on the
        // vertical axes of the root, `justify-self` the height.
        let rect = root_rect(vertical, position, "left:0;right:0;align-self:start");
        assert_eq!(rect.2, 0.0, "{position}");
        let rect = root_rect(vertical, position, "left:0;right:0;justify-self:start");
        assert_eq!(rect.2, 800.0, "{position}");
        let rect = root_rect(vertical, position, "top:0;bottom:0;justify-self:start");
        assert_eq!(rect.3, 0.0, "{position}");
        let rect = root_rect(vertical, position, "top:0;bottom:0;align-self:start");
        assert_eq!(rect.3, 600.0, "{position}");
        // The other way round on the axes of a horizontal root.
        let rect = root_rect("", position, "left:0;right:0;justify-self:start");
        assert_eq!(rect.2, 0.0, "{position}");
        let rect = root_rect("", position, "left:0;right:0;align-self:start");
        assert_eq!(rect.2, 800.0, "{position}");
    }
}

#[test]
fn flex_and_grid_containers_hand_their_vertical_axes_to_their_positioned_boxes() {
    for display in ["display:flex", "display:grid", "display:inline-flex"] {
        let container_css = format!("{display};writing-mode:vertical-rl");
        let rect = sized_rect(&container_css, "left:0;right:0;align-self:start");
        assert_eq!(rect.2, 0.0, "{container_css}");
        let rect = sized_rect(&container_css, "left:0;right:0;justify-self:start");
        assert_eq!(rect.2, 100.0, "{container_css}");
        let rect = sized_rect(&container_css, "top:0;bottom:0;justify-self:start");
        assert_eq!(rect.3, 0.0, "{container_css}");
        let rect = sized_rect(&container_css, "top:0;bottom:0;align-self:start");
        assert_eq!(rect.3, 100.0, "{container_css}");
    }
}

#[test]
fn the_sideways_root_element_gives_the_initial_containing_block_vertical_axes() {
    for writing_mode in ["sideways-rl", "sideways-lr", "vertical-lr"] {
        let root_css = format!("writing-mode:{writing_mode}");
        let rect = root_rect(&root_css, "absolute", "left:0;right:0;align-self:start");
        assert_eq!(rect.2, 0.0, "{writing_mode}");
        let rect = root_rect(&root_css, "absolute", "top:0;bottom:0;justify-self:start");
        assert_eq!(rect.3, 0.0, "{writing_mode}");
    }
}

/// The positions that Chromium gives a 30x20 box with all four insets 10px
/// in the 800x600 initial containing block, for each root element style, with
/// no alignment, `align-self: start | center | end`,
/// `justify-self: start | center | end` and both `end`.
const ROOT_ALIGNMENT_POSITIONS: [(&str, [(f32, f32); 8]); 8] = [
    (
        "",
        [
            (10.0, 10.0),
            (10.0, 10.0),
            (10.0, 290.0),
            (10.0, 570.0),
            (10.0, 10.0),
            (385.0, 10.0),
            (760.0, 10.0),
            (760.0, 570.0),
        ],
    ),
    (
        "direction:rtl",
        [
            (760.0, 10.0),
            (760.0, 10.0),
            (760.0, 290.0),
            (760.0, 570.0),
            (760.0, 10.0),
            (385.0, 10.0),
            (10.0, 10.0),
            (10.0, 570.0),
        ],
    ),
    (
        "writing-mode:vertical-rl",
        [
            (760.0, 10.0),
            (760.0, 10.0),
            (385.0, 10.0),
            (10.0, 10.0),
            (760.0, 10.0),
            (760.0, 290.0),
            (760.0, 570.0),
            (10.0, 570.0),
        ],
    ),
    (
        "writing-mode:vertical-rl;direction:rtl",
        [
            (760.0, 570.0),
            (760.0, 570.0),
            (385.0, 570.0),
            (10.0, 570.0),
            (760.0, 570.0),
            (760.0, 290.0),
            (760.0, 10.0),
            (10.0, 10.0),
        ],
    ),
    (
        "writing-mode:vertical-lr",
        [
            (10.0, 10.0),
            (10.0, 10.0),
            (385.0, 10.0),
            (760.0, 10.0),
            (10.0, 10.0),
            (10.0, 290.0),
            (10.0, 570.0),
            (760.0, 570.0),
        ],
    ),
    (
        "writing-mode:vertical-lr;direction:rtl",
        [
            (10.0, 570.0),
            (10.0, 570.0),
            (385.0, 570.0),
            (760.0, 570.0),
            (10.0, 570.0),
            (10.0, 290.0),
            (10.0, 10.0),
            (760.0, 10.0),
        ],
    ),
    (
        "writing-mode:sideways-rl",
        [
            (760.0, 10.0),
            (760.0, 10.0),
            (385.0, 10.0),
            (10.0, 10.0),
            (760.0, 10.0),
            (760.0, 290.0),
            (760.0, 570.0),
            (10.0, 570.0),
        ],
    ),
    (
        "writing-mode:sideways-lr",
        [
            (10.0, 570.0),
            (10.0, 570.0),
            (385.0, 570.0),
            (760.0, 570.0),
            (10.0, 570.0),
            (10.0, 290.0),
            (10.0, 10.0),
            (760.0, 10.0),
        ],
    ),
];

/// The alignment declarations behind [`ROOT_ALIGNMENT_POSITIONS`].
const ROOT_ALIGNMENTS: [&str; 8] = [
    "",
    "align-self:start",
    "align-self:center",
    "align-self:end",
    "justify-self:start",
    "justify-self:center",
    "justify-self:end",
    "align-self:end;justify-self:end",
];

#[test]
fn the_initial_containing_block_places_its_boxes_on_the_axes_of_the_root_element() {
    for position in ["absolute", "fixed"] {
        for (root_css, expected) in ROOT_ALIGNMENT_POSITIONS {
            for (alignment, &(x, y)) in ROOT_ALIGNMENTS.iter().zip(&expected) {
                let child_css = format!(
                    "left:10px;right:10px;top:10px;bottom:10px;width:30px;height:20px;{alignment}"
                );
                let rect = root_rect(root_css, position, &child_css);
                assert_eq!(
                    (rect.0, rect.1, rect.2, rect.3),
                    (x, y, 30.0, 20.0),
                    "{position} {root_css:?} {alignment:?}"
                );
            }
        }
    }
}

#[test]
fn a_vertical_box_in_a_horizontal_root_leaves_the_boxes_around_it_on_their_own_axes() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let vertical = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:relative;width:100px;height:100px;writing-mode:vertical-rl"),
    );
    let inside = doc.append_element(
        Some(vertical),
        "div",
        Some("display:block;position:absolute;left:0;right:0;width:auto;align-self:start"),
    );
    // Positioned by the initial containing block, on the horizontal axes of the
    // root, after the vertical box has been positioned.
    let outside = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:absolute;left:0;right:0;top:0;width:auto;justify-self:start"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    assert_eq!(absolute_rect(&doc, inside).2, 0.0);
    assert_eq!(absolute_rect(&doc, outside).2, 0.0);
}

/// The page rect of `a`, an empty absolutely positioned child styled
/// `child_css` of `parent`, itself a static child of a 100px positioned square
/// that is styled `container_css`.
fn rect_in_other_axes(
    container_css: &str,
    parent_css: &str,
    child_css: &str,
) -> (f32, f32, f32, f32) {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:block;position:relative;width:100px;height:100px;{container_css}"
        )),
    );
    let parent = doc.append_element(
        Some(container),
        "div",
        Some(format!(
            "display:block;width:100px;height:100px;{parent_css}"
        )),
    );
    let child = doc.append_element(
        Some(parent),
        "div",
        Some(format!(
            "display:block;position:absolute;width:auto;height:auto;{child_css}"
        )),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    absolute_rect(&doc, child)
}

#[test]
fn a_last_baseline_container_on_other_axes_than_the_containing_block_leaves_the_sizing_alone() {
    for display in ["display:block", "display:flex", "display:grid"] {
        // A vertical container in a horizontal containing block: the box fills
        // the height between its insets, as it does without `last baseline`.
        let parent_css = format!("{display};writing-mode:vertical-rl;align-items:last baseline");
        let rect = rect_in_other_axes("", &parent_css, "top:0;bottom:0");
        assert_eq!(rect.3, 100.0, "{parent_css}");
        // And the other way round.
        let parent_css = format!("{display};align-items:last baseline;justify-items:last baseline");
        let rect = rect_in_other_axes("writing-mode:vertical-rl", &parent_css, "left:0;right:0");
        assert_eq!(rect.2, 100.0, "{parent_css}");
    }
}

#[test]
fn a_box_in_a_container_on_other_axes_than_its_containing_block_aligns_on_the_containing_blocks_axes()
 {
    // The container of the box is horizontal inside a vertical containing
    // block. The box aligns between its insets on the axes of its containing
    // block, so `align-self` is read along the horizontal axis, the block axis
    // of `vertical-rl`, whatever the container (Chromium: 0 and 100).
    let rect = rect_in_other_axes(
        "writing-mode:vertical-rl",
        "writing-mode:horizontal-tb",
        "left:0;right:0;align-self:start",
    );
    assert_eq!(rect.2, 0.0);
    let rect = rect_in_other_axes(
        "writing-mode:vertical-rl",
        "writing-mode:horizontal-tb",
        "left:0;right:0;justify-self:start",
    );
    assert_eq!(rect.2, 100.0);
    // With the container on the axes of the containing block, the same holds.
    let rect = rect_in_other_axes(
        "writing-mode:vertical-rl",
        "writing-mode:vertical-rl",
        "left:0;right:0;align-self:start",
    );
    assert_eq!(rect.2, 0.0);
    // And `justify-self` aligns the vertical axis, the inline axis of the
    // containing block.
    let rect = rect_in_other_axes(
        "writing-mode:vertical-rl",
        "writing-mode:horizontal-tb",
        "top:0;bottom:0;justify-self:start",
    );
    assert_eq!(rect.3, 0.0);
    let rect = rect_in_other_axes(
        "writing-mode:vertical-rl",
        "writing-mode:horizontal-tb",
        "top:0;bottom:0;align-self:start",
    );
    assert_eq!(rect.3, 100.0);
}

/// The border box of an absolutely positioned vertical box stretched between
/// all four insets of the 800x600 page, holding one child with a block size
/// of 200px. `css` styles the box after a physical height of 100px and a 5px
/// border.
fn inset_box_holding_a_200px_block(css: &str) -> (f32, f32, f32, f32) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let outer = doc.append_element(
        Some(body),
        "div",
        Some(
            format!(
                "display:block;position:absolute;inset:0;writing-mode:vertical-rl;\
                 inline-size:100px;border:5px solid red;{css}"
            )
            .as_str(),
        ),
    );
    doc.append_element(Some(outer), "div", Some("display:block;block-size:200px"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    absolute_rect(&doc, outer)
}

#[test]
fn a_keyword_block_size_sizes_a_vertical_box_by_its_content_between_its_insets() {
    // The block size of a vertical box is its physical width. A keyword is no
    // `auto`, so the box does not stretch between `left` and `right`, and
    // the end inset is the one the over-constrained box ignores.
    for keyword in ["min-content", "max-content", "fit-content"] {
        assert_eq!(
            inset_box_holding_a_200px_block(&format!("block-size:{keyword}")),
            (0.0, 0.0, 210.0, 110.0),
            "{keyword}"
        );
        assert_eq!(
            inset_box_holding_a_200px_block(&format!("width:{keyword}")),
            (0.0, 0.0, 210.0, 110.0),
            "{keyword}"
        );
    }
    assert_eq!(
        inset_box_holding_a_200px_block("block-size:200px"),
        (0.0, 0.0, 210.0, 110.0)
    );
    // An `auto` block size stretches between the insets.
    assert_eq!(
        inset_box_holding_a_200px_block("block-size:auto"),
        (0.0, 0.0, 800.0, 110.0)
    );
}

/// The rect, relative to a 200x100 vertical containing block styled
/// `containing_css`, of an auto-height absolutely positioned box styled
/// `child_css` that holds a 20px block, inside a static wrapper styled
/// `wrapper_css`.
fn rect_in_a_wrapper(
    containing_css: &str,
    wrapper_css: &str,
    child_css: &str,
) -> (f32, f32, f32, f32) {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let containing = doc.append_element(
        Some(body),
        "div",
        Some(format!(
            "display:block;position:relative;width:200px;height:100px;{containing_css}"
        )),
    );
    let wrapper = doc.append_element(Some(containing), "div", Some(wrapper_css.to_string()));
    let child = doc.append_element(
        Some(wrapper),
        "div",
        Some(format!("display:block;position:absolute;{child_css}")),
    );
    doc.append_element(
        Some(child),
        "div",
        Some("display:block;width:20px;height:20px"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
    let (x, y, ..) = absolute_rect(&doc, containing);
    let (left, top, width, height) = absolute_rect(&doc, child);
    (left - x, top - y, width, height)
}

#[test]
fn a_box_in_a_horizontal_wrapper_aligns_on_the_axes_of_its_vertical_containing_block() {
    // The vertical axis of `vertical-rl` is its inline axis, which
    // `justify-self` aligns, whatever the writing mode of the wrapper that
    // holds the box (Chromium values).
    let insets = "top:10px;bottom:10px;left:0;width:50px";
    for wrapper in [
        "display:block;writing-mode:horizontal-tb",
        "display:flex;writing-mode:horizontal-tb",
        "display:grid;writing-mode:horizontal-tb",
    ] {
        for (alignment, expected) in [
            ("justify-self:center", (0.0, 40.0, 50.0, 20.0)),
            ("justify-self:end", (0.0, 70.0, 50.0, 20.0)),
            ("align-self:center", (0.0, 10.0, 50.0, 80.0)),
            ("align-self:end", (0.0, 10.0, 50.0, 80.0)),
        ] {
            let rect = rect_in_a_wrapper(
                "writing-mode:vertical-rl",
                wrapper,
                &format!("{insets};{alignment}"),
            );
            assert_eq!(rect, expected, "{wrapper} | {alignment}");
        }
    }
    // The horizontal axis is the block axis, which `align-self` aligns.
    let wrapper = "display:block;writing-mode:horizontal-tb";
    let insets = "left:10px;right:10px;top:0;height:30px";
    for (alignment, expected) in [
        ("align-self:center", (90.0, 0.0, 20.0, 30.0)),
        ("align-self:end", (10.0, 0.0, 20.0, 30.0)),
        ("justify-self:center", (10.0, 0.0, 180.0, 30.0)),
    ] {
        let rect = rect_in_a_wrapper(
            "writing-mode:vertical-rl",
            wrapper,
            &format!("{insets};{alignment}"),
        );
        assert_eq!(rect, expected, "{alignment}");
    }
}

#[test]
fn a_box_borrowing_last_baseline_from_a_horizontal_wrapper_keeps_its_axes() {
    // A box that borrows `last baseline` from a container on horizontal axes
    // aligns to the end on the axes of that container, and a box sized by a
    // preferred aspect ratio between its insets keeps the size it takes there,
    // although the containing block is `vertical-rl` (Chromium values).
    let flex = "display:flex;height:100px;align-items:last baseline;writing-mode:horizontal-tb";
    let grid = "display:grid;justify-items:last baseline;writing-mode:horizontal-tb";
    let ratio = "top:0;bottom:0;aspect-ratio:1;contain:size;contain-intrinsic-size:200px 200px";
    for (wrapper, child, expected) in [
        (flex, "left:0;right:0", (0.0, 80.0, 200.0, 20.0)),
        (flex, "top:0;bottom:0", (200.0, 0.0, 20.0, 100.0)),
        (flex, ratio, (200.0, 0.0, 200.0, 200.0)),
        (
            flex,
            "top:0;bottom:0;width:80px;aspect-ratio:1",
            (200.0, 0.0, 80.0, 80.0),
        ),
        (grid, "left:0;right:0", (0.0, 0.0, 200.0, 20.0)),
        (grid, "top:0;bottom:0", (180.0, 0.0, 20.0, 100.0)),
        (grid, ratio, (0.0, 0.0, 200.0, 200.0)),
        (grid, "top:0;bottom:0;height:30px", (180.0, 0.0, 20.0, 30.0)),
        (
            grid,
            "top:0;bottom:0;width:80px;aspect-ratio:1",
            (120.0, 0.0, 80.0, 80.0),
        ),
        (
            grid,
            "top:10px;bottom:10px;height:fit-content;margin-top:auto",
            (180.0, 70.0, 20.0, 20.0),
        ),
        (
            grid,
            "top:10px;bottom:10px;height:fit-content",
            (180.0, 10.0, 20.0, 20.0),
        ),
        (grid, "inset:0;align-self:center", (90.0, 0.0, 20.0, 100.0)),
        (
            grid,
            "top:0;bottom:0;align-self:center;left:0;width:30px",
            (0.0, 0.0, 30.0, 100.0),
        ),
        (
            flex,
            "inset:0;justify-self:center",
            (0.0, 40.0, 200.0, 20.0),
        ),
    ] {
        let rect = rect_in_a_wrapper("writing-mode:vertical-rl", wrapper, child);
        assert_eq!(rect, expected, "{wrapper} | {child}");
    }
}

#[test]
fn a_box_borrowing_last_baseline_from_a_vertical_wrapper_aligns_on_its_axes() {
    // In a horizontal containing block, a box takes the `end` of the block
    // axis of its vertical wrapper for its static position, and aligns
    // between its insets by its own `auto` (Chromium values).
    let flex = "display:flex;writing-mode:vertical-rl;align-items:last baseline";
    let grid = "display:grid;writing-mode:vertical-lr;justify-items:last baseline";
    for (wrapper, child, expected) in [
        (flex, "top:0;bottom:0", (0.0, 0.0, 20.0, 100.0)),
        (flex, "left:0;right:0", (0.0, 0.0, 200.0, 20.0)),
        (flex, "top:0;bottom:0;height:30px", (0.0, 0.0, 20.0, 30.0)),
        (grid, "top:0;bottom:0", (0.0, 0.0, 20.0, 100.0)),
        (grid, "left:0;right:0", (0.0, -20.0, 200.0, 20.0)),
        (grid, "top:0;bottom:0;height:30px", (0.0, 0.0, 20.0, 30.0)),
    ] {
        let rect = rect_in_a_wrapper("", wrapper, child);
        assert_eq!(rect, expected, "{wrapper} | {child}");
    }
}
