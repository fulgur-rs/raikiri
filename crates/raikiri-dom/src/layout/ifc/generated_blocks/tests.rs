use super::*;
use crate::layout::layout_single_page;
use crate::layout::test_support::{page_box_800x600, with_ahem};
use raikiri_style::property::CalcLengthPercentage;

fn block(css: &str) -> GeneratedBlock {
    let fixture = crate::layout::ifc::test_support::sheet_fixture(
        &format!("div::before {{ content: ''; display: block; {css} }}"),
        "",
        |_, _| {},
    );
    let cv = &fixture.cascade.pseudo[&(
        raikiri_style::StyleNodeId::new(fixture.root as u64),
        raikiri_style::PseudoElem::Before,
    )];
    GeneratedBlock::new(
        1,
        2,
        cv,
        (
            shodo::style::LineOptions::default(),
            raikiri_style::ComputedTextIndent::Px(5.0),
        ),
        false,
    )
}

#[test]
fn an_end_token_needs_a_free_bit() {
    assert_eq!(end_token_id(4), Some(4 | END_TOKEN_BIT));
    assert_eq!(end_token_id(END_TOKEN_BIT), None);
}

#[test]
fn lengths_resolve_against_a_basis_only_when_there_is_one() {
    let calc = ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
        percent: 50.0,
        px: 5.0,
    });
    assert_eq!(length_or_auto(&calc, Some(100.0)), Some(55.0));
    assert_eq!(length_or_auto(&calc, None), None);
    let absolute = ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
        percent: 0.0,
        px: 40.0,
    });
    assert_eq!(length_or_auto(&absolute, None), Some(40.0));
    assert_eq!(
        length_or_auto(&ComputedLengthPercentageOrAuto::Percent(10.0), Some(100.0)),
        Some(10.0)
    );
    assert_eq!(
        length_or_auto(&ComputedLengthPercentageOrAuto::Percent(10.0), None),
        None
    );
    assert_eq!(
        length_or_auto(&ComputedLengthPercentageOrAuto::Auto, None),
        None
    );
}

#[test]
fn the_used_height_is_clamped_by_min_and_max() {
    assert_eq!(block("").used_height(12.0, 0.0, None), 12.0);
    assert_eq!(block("max-height: 10px").used_height(12.0, 0.0, None), 10.0);
    assert_eq!(
        block("height: 40px; min-height: 50px").used_height(0.0, 0.0, None),
        50.0
    );
    // A border-box size includes the edges, never below zero.
    assert_eq!(
        block("box-sizing: border-box; height: 5px").used_height(0.0, 10.0, None),
        0.0
    );
    assert_eq!(block("height: 50%").used_height(3.0, 0.0, Some(40.0)), 20.0);
    assert_eq!(block("height: 50%").used_height(3.0, 0.0, None), 3.0);
}

fn insets(css: &str, rtl: bool) -> (f32, f32) {
    let block = block(css);
    block.inline_insets(100.0, rtl, &block.edges(100.0))
}

#[test]
fn an_auto_width_is_set_in_by_margins_border_and_padding() {
    assert_eq!(
        insets("margin: 0 4px 0 3px; padding: 0 2px 0 1px", false),
        (4.0, 6.0)
    );
    assert_eq!(insets("margin: 0 auto", false), (0.0, 0.0));
}

#[test]
fn a_definite_width_leaves_its_room_to_the_end_margin() {
    assert_eq!(
        insets(
            "width: 50px; min-width: 60px; max-width: 55px; padding-left: 10px",
            false
        ),
        (10.0, 30.0)
    );
    assert_eq!(
        insets("box-sizing: border-box; width: 50%; padding: 0 5px", false),
        (5.0, 55.0)
    );
    assert_eq!(insets("width: 50px; margin-left: 10px", true), (50.0, 0.0));
}

#[test]
fn auto_margins_share_the_room_a_definite_width_leaves() {
    assert_eq!(insets("width: 40px; margin: 0 auto", false), (30.0, 30.0));
    assert_eq!(
        insets("width: 40px; margin: 0 10px 0 auto", false),
        (50.0, 10.0)
    );
    assert_eq!(
        insets("width: 40px; margin: 0 auto 0 10px", false),
        (10.0, 50.0)
    );
    // Over-constrained, the auto margins are zero and the end margin gives.
    assert_eq!(insets("width: 120px; margin: 0 auto", false), (0.0, -20.0));
}

#[test]
fn a_definite_or_minimum_width_counts_for_intrinsic_widths() {
    assert_eq!(block("").intrinsic_width(), 0.0);
    assert_eq!(block("width: 50%").intrinsic_width(), 0.0);
    assert_eq!(
        block("width: 40px; padding: 0 5px; margin: 0 3px 0 auto").intrinsic_width(),
        53.0
    );
    assert_eq!(
        block("min-width: 60px; padding-left: 10px").intrinsic_width(),
        70.0
    );
    assert_eq!(block("margin-left: -10px").intrinsic_width(), 0.0);
}

#[test]
fn the_content_widths_count_through_the_box_sizing() {
    // A definite width replaces them; an auto one is clamped.
    assert_eq!(
        block("width: 40px").intrinsic_widths((20.0, 80.0), None),
        (40.0, 40.0)
    );
    assert_eq!(
        block("max-width: 30px; padding-left: 10px").intrinsic_widths((20.0, 80.0), None),
        (30.0, 40.0)
    );
    assert_eq!(
        block("min-width: 50px").intrinsic_widths((20.0, 80.0), None),
        (50.0, 80.0)
    );
    assert_eq!(
        block("padding: 0 5px; margin-left: 3px").intrinsic_widths((20.0, 50.0), None),
        (33.0, 63.0)
    );
    // A size-contained box has no content along its width.
    assert_eq!(
        block("contain: inline-size").intrinsic_widths((20.0, 80.0), None),
        (0.0, 0.0)
    );
    assert_eq!(
        block("contain: inline-size; contain-intrinsic-width: 30px")
            .intrinsic_widths((20.0, 80.0), None),
        (30.0, 30.0)
    );
}

#[test]
fn a_clamped_auto_width_is_placed_as_a_definite_one() {
    assert_eq!(
        insets("max-width: 40px; margin: 0 auto", false),
        (30.0, 30.0)
    );
    assert_eq!(insets("max-width: 40px", true), (60.0, 0.0));
    assert_eq!(insets("min-width: 120px", false), (0.0, -20.0));
    assert_eq!(insets("min-width: 10px; padding: 0 5px", false), (5.0, 5.0));
}

#[test]
fn a_negative_inset_moves_the_line_out_past_the_line_space() {
    let narrowed = |css: &str, rtl: bool, (inline_start, inline_size)| {
        let space = super::super::flow::LineSpace {
            inline_start,
            inline_size,
        };
        let block = block(css);
        let mut bfc = crate::layout::dispatch::block_flow::context::BlockFormattingContext::new();
        let ctx = bfc.root_block_context();
        let (mut y, mut pending, mut leading) = (0.0, CollapsibleMarginSet::ZERO, None);
        let mut flow = flow(&mut y, &mut pending, &mut leading, &ctx);
        flow.rtl = rtl;
        let line = open(&block, flow, &mut |_| None).narrow(space, 100.0);
        (line.inline_start, line.inline_size)
    };
    let all = (0.0, 100.0);
    assert_eq!(
        narrowed("margin: 0 -20px 0 -10px", false, all),
        (-10.0, 130.0)
    );
    assert_eq!(
        narrowed("margin: 0 -20px 0 -10px", true, all),
        (-10.0, 130.0)
    );
    assert_eq!(narrowed("margin: 0 15px 0 5px", false, all), (5.0, 80.0));
    // A float at the end or the start keeps its room.
    assert_eq!(narrowed("width: 120px", false, (0.0, 80.0)), (0.0, 80.0));
    assert_eq!(narrowed("width: 120px", true, (20.0, 80.0)), (20.0, 80.0));
}

#[test]
fn logical_clear_sides_are_not_mapped() {
    assert_eq!(block("clear: left").clear, Clear::Left);
    assert_eq!(block("clear: right").clear, Clear::Right);
    assert_eq!(block("clear: inline-start").clear, Clear::None);
}

/// The pieces of the generated blocks of a paragraph of `root_css` with the
/// text `AA`, which `sheet` styles, and its lines, on a page of 800x600.
fn vertical_pieces(
    sheet: &str,
    root_css: &str,
) -> (
    crate::Document,
    usize,
    Vec<crate::layout::GeneratedBlockPiece>,
) {
    let mut fixture =
        crate::layout::ifc::test_support::sheet_fixture(sheet, root_css, |doc, root| {
            doc.append_text(root, "AA");
        });
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let pieces = fixture.doc.nodes[fixture.root].ifc_generated_block_pieces();
    (fixture.doc, fixture.root, pieces)
}

#[test]
fn a_vertical_paragraph_sets_a_block_before_along_its_block_axis() {
    let (doc, root, pieces) = vertical_pieces(
        "div::before { content: 'X'; display: block; width: 30px; margin: 10px }",
        "writing-mode: vertical-rl; height: 60px; line-height: 10px",
    );
    let root = &doc.nodes[root];
    // The box's own line and the paragraph's one.
    assert_eq!(root.ifc_lines().expect("lines").len(), 2);
    // Its 30px and 10px margins on both sides take the block extent: the
    // paragraph's line is 10px wide beside them.
    assert_eq!(root.layout.size.width, 60.0);
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    // From the right, the block start, the box leaves its 10px margin, takes
    // 30px, and leaves 10px before the line. Along the root's inline axis it
    // spans the 60px less its margins.
    assert_eq!(
        piece.border_box,
        BoxRect {
            x: 20.0,
            y: 10.0,
            width: 30.0,
            height: 40.0
        }
    );
    assert!(piece.has_block_start_edge && piece.has_block_end_edge);
}

#[test]
fn a_token_is_found_past_a_stale_hint() {
    let base = block("");
    let blocks = [
        GeneratedBlock {
            start: 3,
            end: 4,
            ..base.clone()
        },
        GeneratedBlock {
            start: 5,
            end: 6,
            ..base.clone()
        },
    ];
    assert!(matches!(token(&blocks, 6, 0), Some((1, Token::End(_)))));
    assert!(matches!(token(&blocks, 3, 0), Some((0, Token::Start(_)))));
    assert!(token(&blocks, 7, 1).is_none());
}

fn flow<'a, 'b>(
    y: &'a mut f32,
    pending: &'a mut CollapsibleMarginSet,
    leading: &'a mut Option<CollapsibleMarginSet>,
    ctx: &'a BlockContext<'b>,
) -> Flow<'a, 'b> {
    Flow {
        y,
        pending,
        leading_block_margin: leading,
        lines: &[],
        ctx,
        width: 100.0,
        content_left: 0.0,
        top_edge: 0.0,
        definite_height: None,
        at_start: false,
        top_margin_escapes: false,
        rtl: false,
        item_basis: None,
    }
}

#[test]
fn a_continued_box_takes_the_rest_of_its_height_in_the_next_fragmentainer() {
    let close_after = |css: &str| {
        let block = block(&format!("padding-top: 10px; {css}"));
        let mut bfc = crate::layout::dispatch::block_flow::context::BlockFormattingContext::new();
        let ctx = bfc.root_block_context();
        let (mut y, mut pending, mut leading) = (0.0, CollapsibleMarginSet::ZERO, None);
        let open = open(
            &block,
            flow(&mut y, &mut pending, &mut leading, &ctx),
            &mut |_| None,
        );
        // The box fills two 40px fragmentainers, 70px of content, then its
        // lines take 30px of the next.
        let open = open.continued(40.0).continued(40.0);
        y = 30.0;
        close(&block, open, flow(&mut y, &mut pending, &mut leading, &ctx));
        (y, pending.resolve())
    };
    assert_eq!(
        close_after("height: 140px; padding-bottom: 5px; margin-bottom: 3px"),
        (75.0, 3.0)
    );
    assert_eq!(close_after("max-height: 50px"), (0.0, 0.0));
    assert_eq!(close_after(""), (30.0, 0.0));
}

/// The paragraph `text` styled `root_css`, laid out with the generated
/// blocks of `sheet`: its lines and the boxes the line loop placed.
fn placed(sheet: &str, root_css: &str, text: &str) -> (Vec<shodo::Line>, Vec<PlacedBlock>) {
    let mut fixture =
        crate::layout::ifc::test_support::sheet_fixture(sheet, root_css, |doc, root| {
            doc.append_text(root, text);
        });
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let lines = fixture.doc.nodes[fixture.root]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("lines");
    (lines.lines.to_vec(), lines.placed_blocks.clone())
}

const TEN_PX: &str = "font: 10px/10px Ahem; width: 100px";

#[test]
fn the_line_loop_records_the_border_box_of_a_block_before() {
    let (lines, blocks) = placed(
        "div::before { content: 'B B'; display: block; width: 10px; margin-left: 4px; \
         padding: 5px 1px 3px; border-top: 2px solid }",
        TEN_PX,
        "A",
    );
    assert_eq!(lines.len(), 3);
    let [block] = blocks.as_slice() else {
        panic!("one placed block: {blocks:?}")
    };
    assert_eq!(
        block.border_box,
        BoxRect {
            x: 4.0,
            y: 0.0,
            width: 12.0,
            height: 30.0
        }
    );
    assert_eq!(
        block.content_box,
        BoxRect {
            x: 5.0,
            y: 7.0,
            width: 10.0,
            height: 20.0
        }
    );
    assert_eq!((block.first_line, block.end_line), (0, 2));
}

#[test]
fn an_empty_block_after_is_placed_below_the_lines_and_one_collapsed_through_is_not() {
    let (_, blocks) = placed(
        "div::after { content: ''; display: block; height: 4px }",
        TEN_PX,
        "A",
    );
    let [block] = blocks.as_slice() else {
        panic!("one placed block: {blocks:?}")
    };
    assert_eq!(block.border_box.y, 10.0);
    assert_eq!(block.border_box.height, 4.0);
    assert_eq!((block.first_line, block.end_line), (1, 1));
    let (_, blocks) = placed(
        "div::after { content: ''; display: block; margin: 5px }",
        TEN_PX,
        "A",
    );
    assert!(blocks.is_empty());
}

#[test]
fn a_vertical_paragraph_places_a_block_box_on_its_own_axes() {
    let (lines, blocks) = placed(
        "div::before { content: 'X'; display: block; background: red; margin-top: 3px; \
         margin-right: 5px; padding-left: 2px }",
        "writing-mode: vertical-rl; height: 60px; font: 10px/10px Ahem",
        "AA",
    );
    let [block] = blocks.as_slice() else {
        panic!("one placed block: {blocks:?}")
    };
    // The line loop works on the root's axes: along the inline axis the
    // box leaves the physical top margin, its inline start; across them the
    // right margin comes before it, as that is the block start, and the
    // left padding is its block end, beside the 10px line.
    assert_eq!(
        block.border_box,
        BoxRect {
            x: 3.0,
            y: 5.0,
            width: 57.0,
            height: 12.0
        }
    );
    assert_eq!(lines.len(), 2);
}

#[test]
fn a_vertical_lr_paragraph_sets_a_block_before_from_the_left() {
    let (_, _, pieces) = vertical_pieces(
        "div::before { content: ''; display: block; width: 30px; height: 20px; margin: 4px 0 0 6px }",
        "writing-mode: vertical-lr; height: 60px; line-height: 10px",
    );
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    assert_eq!(
        piece.border_box,
        BoxRect {
            x: 6.0,
            y: 4.0,
            width: 30.0,
            height: 20.0
        }
    );
}

#[test]
fn a_sideways_lr_paragraph_that_runs_from_the_top_sets_a_block_before_from_the_top() {
    let (_, _, pieces) = vertical_pieces(
        "div::before { content: ''; display: block; width: 30px; height: 20px; margin-top: 4px }",
        "writing-mode: sideways-lr; direction: rtl; height: 60px; line-height: 10px",
    );
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    // The inline start is the top, so the 4px margin is above the box.
    assert_eq!(
        piece.border_box,
        BoxRect {
            x: 0.0,
            y: 4.0,
            width: 30.0,
            height: 20.0
        }
    );
}

#[test]
fn a_block_after_of_a_vertical_paragraph_follows_its_lines() {
    let (_, _, pieces) = vertical_pieces(
        "div::after { content: ''; display: block; width: 8px; height: 12px }",
        "writing-mode: vertical-lr; height: 60px; font: 10px/10px Ahem",
    );
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    // The one 10px line of the text is first, from the left.
    assert_eq!(
        piece.border_box,
        BoxRect {
            x: 10.0,
            y: 0.0,
            width: 8.0,
            height: 12.0
        }
    );
}

#[test]
fn a_vertical_paragraph_records_forced_page_breaks_like_a_horizontal_one() {
    let sheet = "div::before { content: ''; display: block; width: 4px; break-before: page } \
                 div::after { content: ''; display: block; width: 4px; break-after: page }";
    for (root_css, expected) in [
        (
            "writing-mode: vertical-rl; height: 60px; font: 10px/10px Ahem",
            1,
        ),
        ("height: 60px; font: 10px/10px Ahem", 1),
    ] {
        let mut fixture =
            crate::layout::ifc::test_support::sheet_fixture(sheet, root_css, |doc, root| {
                doc.append_text(root, "AA");
            });
        layout_single_page(
            with_ahem(&mut fixture.doc),
            &fixture.cascade,
            page_box_800x600(),
        )
        .expect("layout");
        let lines = fixture.doc.nodes[fixture.root]
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .expect("lines");
        // The box after the text asks for a break; the one before it has no
        // line above it.
        assert_eq!(lines.forced_breaks.len(), expected, "{root_css}");
    }
}

/// The physical pieces of the generated blocks of a paragraph of `root_css`
/// whose text `AA` follows spans styled by `floats`, and the pieces of the
/// inline boxes on its lines, on a page of 800x600.
fn pieces_after_floats(
    sheet: &str,
    root_css: &str,
    floats: &[&str],
) -> (
    Vec<crate::layout::GeneratedBlockPiece>,
    Vec<crate::layout::InlineBoxPiece>,
) {
    let mut fixture =
        crate::layout::ifc::test_support::sheet_fixture(sheet, root_css, |doc, root| {
            for float_css in floats {
                crate::layout::ifc::test_support::span(doc, root, float_css);
            }
            doc.append_text(root, "AA");
        });
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let root = &fixture.doc.nodes[fixture.root];
    (
        root.ifc_generated_block_pieces(),
        root.ifc_inline_boxes().expect("lines"),
    )
}

#[test]
fn a_paragraph_that_runs_from_the_bottom_sets_a_block_before_from_the_bottom() {
    // Chromium's border boxes: the inline start is the bottom, so the box
    // keeps its 3px bottom margin there and gives up its top one, the end
    // side, to its definite inline size.
    for (root_css, expected) in [
        (
            "writing-mode: vertical-rl; direction: rtl",
            rect(14.0, 37.0, 30.0, 20.0),
        ),
        (
            "writing-mode: vertical-lr; direction: rtl",
            rect(4.0, 37.0, 30.0, 20.0),
        ),
        ("writing-mode: sideways-lr", rect(4.0, 37.0, 30.0, 20.0)),
    ] {
        let (pieces, _) = pieces_after_floats(
            "div::before { content: ''; display: block; width: 30px; height: 20px; \
             margin: 1px 2px 3px 4px }",
            &format!("{root_css}; height: 60px; font: 10px/10px Ahem"),
            &[],
        );
        let [piece] = pieces[..] else {
            panic!("one piece for {root_css}: {pieces:?}")
        };
        assert_eq!(piece.border_box, expected, "{root_css}");
    }
}

#[test]
fn the_lines_of_a_box_that_runs_from_the_bottom_start_at_its_bottom() {
    // The box's 5px bottom margin is its inline start and its 3px top
    // padding its inline end: its line starts at the box's bottom.
    for (root_css, expected) in [
        (
            "writing-mode: vertical-rl; direction: rtl",
            rect(0.0, 0.0, 8.0, 55.0),
        ),
        ("writing-mode: sideways-lr", rect(10.0, 0.0, 8.0, 55.0)),
    ] {
        let (pieces, inline_boxes) = pieces_after_floats(
            "div::after { content: 'X'; display: block; width: 8px; margin-bottom: 5px; \
             padding-top: 3px }",
            &format!("{root_css}; height: 60px; font: 10px/10px Ahem"),
            &[],
        );
        let [piece] = pieces[..] else {
            panic!("one piece for {root_css}: {pieces:?}")
        };
        assert_eq!(piece.border_box, expected, "{root_css}");
        // Chromium sets the glyph 45px down, 10px above the box's content
        // end at 55px.
        let [text] = inline_boxes[..] else {
            panic!("one inline box for {root_css}: {inline_boxes:?}")
        };
        assert_eq!(
            (text.border_box.y, text.border_box.height),
            (45.0, 10.0),
            "{root_css}"
        );
    }
}

#[test]
fn a_box_that_runs_from_the_bottom_goes_beside_a_float_at_its_start() {
    // A 30px left float goes to the line-left side, the top of a
    // `vertical-*` root and the bottom of a `sideways-lr` one. The box takes
    // the inline start of the room the float leaves, the end next to the
    // float when that is the start, as in Chromium; a bottom margin at the
    // start moves it up.
    let float = "float: left; width: 30px; height: 20px";
    for (css, root_css, expected) in [
        (
            "height: 20px",
            "writing-mode: vertical-rl; direction: rtl",
            rect(10.0, 40.0, 10.0, 20.0),
        ),
        (
            "height: 20px; margin-top: 3px; margin-bottom: 5px",
            "writing-mode: vertical-lr; direction: rtl",
            rect(10.0, 35.0, 10.0, 20.0),
        ),
        (
            "height: 20px",
            "writing-mode: sideways-lr",
            rect(10.0, 20.0, 10.0, 20.0),
        ),
        (
            "height: 20px",
            "writing-mode: sideways-lr; direction: rtl",
            rect(10.0, 0.0, 10.0, 20.0),
        ),
    ] {
        let (pieces, _) = pieces_after_floats(
            &format!(
                "div::after {{ content: ''; display: block; overflow: hidden; width: 10px; {css} }}"
            ),
            &format!("{root_css}; height: 60px; font: 10px/10px Ahem"),
            &[float],
        );
        let [piece] = pieces[..] else {
            panic!("one piece for {root_css}: {pieces:?}")
        };
        assert_eq!(piece.border_box, expected, "{root_css}");
    }
}

#[test]
fn a_box_takes_the_sides_of_a_vertical_root() {
    let base = block("margin: 1px 2px 3px 4px; width: 50px; height: 60px; min-width: 5px");
    let rl = base.clone().on_root_axes(WritingMode::VerticalRl, false);
    // The block start is the right, the inline start the top.
    assert!(rl.on_root_axes);
    assert_eq!(rl.margin.top, base.margin.right);
    assert_eq!(rl.margin.right, base.margin.bottom);
    assert_eq!(rl.margin.bottom, base.margin.left);
    assert_eq!(rl.margin.left, base.margin.top);
    assert_eq!(
        (rl.width, rl.height),
        (base.height.clone(), base.width.clone())
    );
    assert_eq!(rl.min_height, base.min_width);
    let lr = base.clone().on_root_axes(WritingMode::VerticalLr, false);
    assert_eq!(lr.margin.top, base.margin.left);
    assert_eq!(lr.margin.bottom, base.margin.right);
    // A horizontal root keeps the box.
    let kept = base.clone().on_root_axes(WritingMode::HorizontalTb, false);
    assert!(!kept.on_root_axes);
    assert_eq!(kept.margin.top, base.margin.top);
    assert_eq!(kept.width, base.width);
    // A root whose inline axis runs from the bottom starts the box there.
    for bottom_up in [
        base.clone().on_root_axes(WritingMode::VerticalRl, true),
        base.clone().on_root_axes(WritingMode::SidewaysLr, false),
    ] {
        assert!(bottom_up.on_root_axes);
        assert_eq!(bottom_up.margin.left, base.margin.bottom);
        assert_eq!(bottom_up.margin.right, base.margin.top);
    }
    // `sideways-lr` with a right-to-left direction runs from the top.
    let top_down = base.clone().on_root_axes(WritingMode::SidewaysLr, true);
    assert!(top_down.on_root_axes);
    assert_eq!(top_down.margin.left, base.margin.top);
}

#[test]
fn a_block_box_is_cut_where_pagination_moves_its_lines() {
    let (lines, blocks) = placed(
        "div::before { content: 'B B'; display: block; width: 10px; \
         padding: 5px 0 3px; border-top: 2px solid }",
        TEN_PX,
        "A",
    );
    let block = blocks[0];
    // Unmoved, the box is one piece with both edges.
    let [whole] = block.pieces(&lines, |_| 0.0)[..] else {
        panic!("one piece")
    };
    assert_eq!(whole.border_box, block.border_box);
    assert_eq!(whole.line, 0);
    assert!(whole.has_block_start_edge && whole.has_block_end_edge);
    // The box's second line, 17px down, goes 7px further down with the
    // rest of the box below it.
    let pieces = block.pieces(&lines, |index| if index >= 1 { 7.0 } else { 0.0 });
    let [top, bottom] = pieces[..] else {
        panic!("two pieces: {pieces:?}")
    };
    assert_eq!((top.border_box.y, top.border_box.height), (0.0, 17.0));
    assert_eq!((top.content_box.y, top.content_box.height), (7.0, 10.0));
    assert_eq!((top.line, top.shift), (0, 0.0));
    assert!(top.has_block_start_edge && !top.has_block_end_edge);
    assert_eq!(
        (bottom.border_box.y, bottom.border_box.height),
        (24.0, 13.0)
    );
    assert_eq!(
        (bottom.content_box.y, bottom.content_box.height),
        (24.0, 10.0)
    );
    assert_eq!((bottom.line, bottom.shift), (1, 7.0));
    assert!(!bottom.has_block_start_edge && bottom.has_block_end_edge);
    assert_eq!(bottom.joined_border_box.y, 7.0);
    assert_eq!(bottom.joined_content_box.y, 14.0);
    // A move of every line also moves the edges above the first one.
    let [moved] = block.pieces(&lines, |_| 5.0)[..] else {
        panic!("one piece")
    };
    assert_eq!(moved.border_box.y, 5.0);
}

#[test]
fn a_box_without_lines_moves_with_the_line_above_it() {
    let (lines, blocks) = placed(
        "div::after { content: ''; display: block; height: 4px }",
        TEN_PX,
        "A",
    );
    let pieces = blocks[0].pieces(&lines, |index| if index >= 1 { 9.0 } else { 3.0 });
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    assert_eq!(
        (piece.border_box.y, piece.line, piece.shift),
        (13.0, 0, 3.0)
    );
    assert!(piece.has_block_start_edge && piece.has_block_end_edge);
}

#[test]
fn the_top_of_a_block_box_moves_with_its_first_line() {
    let (lines, blocks) = placed(
        "div::after { content: 'B'; display: block; padding-top: 5px; border-top: 1px solid }",
        TEN_PX,
        "A",
    );
    let block = blocks[0];
    assert_eq!((block.first_line, block.end_line), (1, 2));
    // Pagination moves the box's line, not the line above it: the top edge
    // and padding go with the line.
    let pieces = block.pieces(&lines, |index| if index >= 1 { 9.0 } else { 0.0 });
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    assert_eq!((piece.border_box.y, piece.border_box.height), (19.0, 16.0));
    assert_eq!((piece.line, piece.shift), (1, 9.0));
    assert!(piece.has_block_start_edge && piece.has_block_end_edge);
}

#[test]
fn a_line_overflowing_below_the_box_does_not_cut_it() {
    let (lines, blocks) = placed(
        "div::before { content: 'B B'; display: block; width: 10px; height: 5px }",
        TEN_PX,
        "A",
    );
    let block = blocks[0];
    assert_eq!(block.border_box.height, 5.0);
    // The box's second line overflows below its 5px border box, so moving
    // it leaves the box whole.
    let pieces = block.pieces(&lines, |index| if index >= 1 { 7.0 } else { 0.0 });
    let [piece] = pieces[..] else {
        panic!("one piece: {pieces:?}")
    };
    assert_eq!((piece.border_box.y, piece.border_box.height), (0.0, 5.0));
    assert!(piece.has_block_start_edge && piece.has_block_end_edge);
}

/// The inline start of the first glyph run of each line.
fn line_starts(lines: &[shodo::Line]) -> Vec<f32> {
    lines
        .iter()
        .map(|line| {
            line.fragments()
                .find_map(|fragment| match fragment {
                    shodo::Fragment::GlyphRun(run) => Some(run.inline_start()),
                    _ => None,
                })
                .expect("a glyph run")
        })
        .collect()
}

#[test]
fn a_negative_start_margin_sets_the_lines_of_a_block_box_out_with_it() {
    let starts = |root: &str, before: &str, text: &str| {
        let (lines, _) = placed(
            &format!("div::before {{ content: '{text}'; display: block; {before} }}"),
            &format!("font: 10px/10px Ahem; {root}"),
            "A",
        );
        line_starts(&lines)
    };
    let ltr = "width: 100px";
    // The lines start where the box's content box does, 20px before the
    // paragraph's, and every line of the box is 120px wide.
    assert_eq!(starts(ltr, "margin-left: -20px", "B"), [-20.0, 0.0]);
    assert_eq!(
        starts(ltr, "margin-left: -20px", "BBBBB BBBBB BBBBB"),
        [-20.0, -20.0, 0.0]
    );
    // The box's own indent and alignment are measured from there.
    assert_eq!(
        starts(
            ltr,
            "margin-left: -20px; text-indent: 10px",
            "BBBBB BBBBB BBBBB"
        ),
        [-10.0, -20.0, 0.0]
    );
    assert_eq!(
        starts(
            ltr,
            "margin-left: -20px; text-indent: 10px hanging",
            "BBBBB BBBBB BBBBB"
        ),
        [-20.0, -10.0, 0.0]
    );
    assert_eq!(
        starts(ltr, "margin-left: -20px; text-align: center", "B"),
        [35.0, 0.0]
    );
    // The lines after a preserved line feed as well.
    assert_eq!(
        starts(ltr, "margin-left: -20px; white-space: pre", "B\\A B"),
        [-20.0, -20.0, 0.0]
    );
    // The start is the right in a right-to-left paragraph and the bottom of
    // one that runs from the bottom; line starts are along the inline axis.
    assert_eq!(
        starts("width: 100px; direction: rtl", "margin-right: -20px", "B"),
        [-20.0, 0.0]
    );
    assert_eq!(
        starts(
            "height: 100px; writing-mode: vertical-rl; direction: rtl",
            "margin-bottom: -20px",
            "B"
        ),
        [-20.0, 0.0]
    );
    assert_eq!(
        starts(
            "height: 100px; writing-mode: sideways-lr",
            "margin-bottom: -20px",
            "B"
        ),
        [-20.0, 0.0]
    );
}

#[test]
fn a_box_wholly_before_the_content_box_keeps_its_own_width_for_its_lines() {
    // Its lines start where the box does, 200px before the content box, and
    // wrap at the box's 50px, as in Chromium.
    let (lines, _) = placed(
        "div::before { content: 'BBBB BBBB'; display: block; width: 50px; margin-left: -200px }",
        TEN_PX,
        "A",
    );
    assert_eq!(line_starts(&lines), [-200.0, -200.0, 0.0]);
}

#[test]
fn a_line_set_out_by_a_negative_start_margin_still_goes_below_a_float_it_does_not_fit_beside() {
    let lines = |float: &str, text: &str| {
        let (lines, _) = placed_after_floats(
            &format!("div::after {{ content: '{text}'; display: block; margin-left: -20px }}"),
            TEN_PX,
            &[&format!("{float}; width: 30px; height: 30px")],
            "A",
        );
        let tops = lines.iter().map(|line| line.block_offset());
        tops.zip(line_starts(&lines)).collect::<Vec<_>>()
    };
    // Beside a float on the right the box's line is 90px wide: a 100px word
    // goes below the float, a 90px one stays beside it.
    assert_eq!(lines("float: right", "BBBBBBBBBB")[1], (30.0, -20.0));
    assert_eq!(lines("float: right", "BBBBBBBBB")[1], (10.0, -20.0));
    assert_eq!(lines("float: left", "BBBBBBBBBB")[1], (30.0, -20.0));
}

#[test]
fn a_line_set_out_by_a_negative_start_margin_is_not_beside_floats() {
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        "div::before { content: 'B'; display: block; margin-left: -20px }",
        TEN_PX,
        |doc, root| {
            doc.append_text(root, "A");
        },
    );
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let lines = fixture.doc.nodes[fixture.root]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("lines");
    assert!(!lines.beside_floats);
}

#[test]
fn the_lines_of_a_block_box_take_its_own_alignment_and_indent() {
    let starts = |before: &str| {
        let (lines, _) = placed(
            &format!("div::before {{ content: 'B B B'; display: block; {before} }}"),
            &format!("{TEN_PX}; text-indent: 7px"),
            "A",
        );
        line_starts(&lines)
    };
    // The box inherits the paragraph's indent, which it may override; the
    // line after the box is not the paragraph's first.
    assert_eq!(starts(""), [7.0, 0.0]);
    assert_eq!(starts("text-indent: 20px"), [20.0, 0.0]);
    // A percentage indent is of the box's own width.
    assert_eq!(starts("text-indent: 10%; margin-left: 20px"), [28.0, 0.0]);
    assert_eq!(starts("text-align: right; text-indent: 0"), [50.0, 0.0]);
    // Only the box's first line is indented, unless the indent hangs.
    assert_eq!(starts("width: 30px; text-indent: 10px"), [10.0, 0.0, 0.0]);
    assert_eq!(
        starts("width: 30px; text-indent: 20px hanging"),
        [0.0, 20.0, 0.0]
    );
    // A box of the opposite direction aligns to its own start and end.
    assert_eq!(starts("direction: rtl; text-indent: 0"), [50.0, 0.0]);
    assert_eq!(
        starts("direction: rtl; text-indent: 0; text-align: end"),
        [0.0, 0.0]
    );
}

#[test]
fn start_and_end_alignments_resolve_to_the_box_sides() {
    use shodo::style::{LineOptions, TextAlign, TextAlignLast};
    let aligned = |text_align, text_align_last, rtl| {
        let mut options = LineOptions {
            text_align,
            text_align_last,
            ..LineOptions::default()
        };
        align_physically(&mut options, rtl);
        (options.text_align, options.text_align_last)
    };
    assert_eq!(
        aligned(TextAlign::Start, TextAlignLast::End, true),
        (TextAlign::Right, TextAlignLast::Left)
    );
    assert_eq!(
        aligned(TextAlign::End, TextAlignLast::Start, false),
        (TextAlign::Right, TextAlignLast::Left)
    );
    // The last line of justified text goes to the box's start.
    assert_eq!(
        aligned(TextAlign::Justify, TextAlignLast::Auto, true),
        (TextAlign::Justify, TextAlignLast::Right)
    );
    assert_eq!(
        aligned(TextAlign::Center, TextAlignLast::Auto, true),
        (TextAlign::Center, TextAlignLast::Auto)
    );
}

#[test]
fn a_box_whose_first_line_moves_on_starts_its_lines_in_the_next_fragmentainer() {
    let block = block("");
    let mut bfc = crate::layout::dispatch::block_flow::context::BlockFormattingContext::new();
    let ctx = bfc.root_block_context();
    let (mut y, mut pending, mut leading) = (0.0, CollapsibleMarginSet::ZERO, None);
    let open = open(
        &block,
        flow(&mut y, &mut pending, &mut leading, &ctx),
        &mut |_| None,
    );
    let first = |open: &OpenBlock, lines| {
        let (options, first) = open.line_options(lines);
        assert_eq!(options.text_indent.length, 5.0);
        first
    };
    assert!(first(&open, 0));
    assert!(!first(&open, 1));
    // No line of the box fits the first fragmentainer: its first line is
    // still to come.
    let open = open.after(0).continued(40.0);
    assert!(first(&open, 0));
    // A line of the box was laid out before the break.
    assert!(!first(&open.after(1).continued(40.0), 0));
}

/// The forced breaks of `css`'s box after `lines_before` lines, given
/// `lines` lines laid out at its end and the border-box top of its placement.
fn forced_breaks_of(
    css: &str,
    lines_before: usize,
    lines: usize,
    placed_at: Option<f32>,
) -> Vec<ForcedBreak> {
    let block = block(css);
    let mut bfc = crate::layout::dispatch::block_flow::context::BlockFormattingContext::new();
    let ctx = bfc.root_block_context();
    let (mut y, mut pending, mut leading) = (0.0, CollapsibleMarginSet::ZERO, None);
    let open = OpenBlock {
        lines_before,
        ..open(
            &block,
            flow(&mut y, &mut pending, &mut leading, &ctx),
            &mut |_| None,
        )
    };
    let rect = |y| BoxRect {
        x: 0.0,
        y,
        width: 100.0,
        height: 20.0,
    };
    let placed = placed_at.map(|top| PlacedBlock {
        node: 1,
        border_box: rect(top),
        content_box: rect(top),
        first_line: lines_before,
        end_line: lines,
    });
    block.forced_breaks(&open, placed.as_ref(), lines).collect()
}

#[test]
fn a_box_asks_for_the_forced_breaks_before_and_after_it() {
    assert_eq!(
        forced_breaks_of(
            "break-before:page;break-after:always;margin-top:7px",
            3,
            5,
            Some(61.0)
        ),
        [
            ForcedBreak {
                line: 3,
                value: BreakBetween::Page,
                box_top: Some(61.0),
                gap: 7.0,
            },
            ForcedBreak {
                line: 5,
                value: BreakBetween::Always,
                box_top: None,
                gap: 0.0,
            },
        ]
    );
}

#[test]
fn a_box_at_the_start_of_its_paragraph_has_no_line_to_break_before() {
    let breaks = forced_breaks_of("break-before:page;break-after:page", 0, 2, None);
    assert_eq!(breaks.len(), 1);
    assert_eq!((breaks[0].line, breaks[0].value), (2, BreakBetween::Page));
}

#[test]
fn only_page_and_always_breaks_are_forced() {
    for value in ["auto", "avoid", "avoid-page", "column"] {
        assert!(
            forced_breaks_of(
                &format!("break-before:{value};break-after:{value}"),
                1,
                2,
                None
            )
            .is_empty(),
            "{value}"
        );
    }
}

#[test]
fn page_spread_breaks_are_forced_like_page() {
    for (keyword, value) in [
        ("left", BreakBetween::Left),
        ("right", BreakBetween::Right),
        ("recto", BreakBetween::Recto),
        ("verso", BreakBetween::Verso),
    ] {
        let breaks = forced_breaks_of(
            &format!("break-before:{keyword};break-after:{keyword}"),
            1,
            2,
            None,
        );
        assert_eq!(
            breaks
                .iter()
                .map(|forced| (forced.line, forced.value))
                .collect::<Vec<_>>(),
            [(1, value), (2, value)],
            "{keyword}"
        );
    }
}

#[test]
fn a_block_box_split_across_fragmentainers_indents_only_its_first_line() {
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        "div::before { content: 'B B B B'; display: block; text-indent: 5px; width: 20px }",
        "font: 10px/10px Ahem",
        |_, _| {},
    );
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    // Fragmentainers two lines tall: the box's first two lines fill the
    // first, its last two go on in the second.
    let lines = {
        let session_cascade = crate::layout::test_support::cascaded(&fixture.doc);
        let mut session =
            crate::layout::context::LayoutSession::bridged(&mut fixture.doc, &session_cascade);
        crate::layout::ifc::boxes::layout_with_boxes_in_fragmentainers(
            &mut session,
            fixture.root,
            crate::layout::ifc::flow::FlowGeometry::horizontal(100.0, (0.0, 0.0), 0.0),
            crate::fragment::FragmentationContext {
                rtl: false,
                available_width: 200.0,
                available_height: Some(20.0),
                column_fill: raikiri_style::property::ColumnFillValue::Auto,
                column_width: 100.0,
                column_count: 2,
                column_gap: 0.0,
                column_index: 0,
                origin_x: 0.0,
                origin_y: 0.0,
                orphans: 1,
                widows: 1,
            },
            false,
        )
    };
    assert_eq!(line_starts(&lines.lines), [5.0, 0.0, 0.0, 0.0]);
    // Each fragmentainer records the lines of the box it holds.
    assert_eq!(lines.generated_block_lines, [(0, 2), (2, 4)]);
}

/// Where each line of a `white-space: pre-wrap` paragraph starts when its
/// fragmentainers are two lines tall: two short lines, then a line of eight
/// glyphs that opens the second fragmentainer beside a 20px float.
fn line_starts_beside_a_float_in_the_second_fragmentainer(text_indent: &str) -> Vec<f32> {
    let style = format!(
        "font: 10px/10px Ahem; white-space: pre-wrap; width: 100px; text-indent: {text_indent}"
    );
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture("", &style, |doc, root| {
        doc.append_text(root, "A\nA\n");
        crate::layout::ifc::test_support::span(doc, root, "float: left; width: 20px; height: 10px");
        doc.append_text(root, "AAAAAAAA");
    });
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let lines = {
        let session_cascade = crate::layout::test_support::cascaded(&fixture.doc);
        let mut session =
            crate::layout::context::LayoutSession::bridged(&mut fixture.doc, &session_cascade);
        crate::layout::ifc::boxes::layout_with_boxes_in_fragmentainers(
            &mut session,
            fixture.root,
            crate::layout::ifc::flow::FlowGeometry::horizontal(100.0, (0.0, 0.0), 0.0),
            crate::fragment::FragmentationContext {
                rtl: false,
                available_width: 200.0,
                available_height: Some(20.0),
                column_fill: raikiri_style::property::ColumnFillValue::Auto,
                column_width: 100.0,
                column_count: 2,
                column_gap: 0.0,
                column_index: 0,
                origin_x: 0.0,
                origin_y: 0.0,
                orphans: 1,
                widows: 1,
            },
            false,
        )
    };
    line_starts(&lines.lines)
}

#[test]
fn a_line_opening_a_later_fragmentainer_is_not_the_paragraphs_first_line() {
    // Unindented, the 80px line fits beside the float.
    assert_eq!(
        line_starts_beside_a_float_in_the_second_fragmentainer("10px"),
        [10.0, 0.0, 20.0]
    );
}

#[test]
fn a_line_after_a_forced_break_in_an_earlier_fragmentainer_keeps_its_indent() {
    // With its each-line indent the line no longer fits and moves below the
    // float.
    assert_eq!(
        line_starts_beside_a_float_in_the_second_fragmentainer("10px each-line"),
        [10.0, 10.0, 10.0]
    );
}

/// The paragraph `text` styled `root_css`, with floats styled `floats` before
/// it, laid out with the generated blocks of `sheet`: its lines and the boxes
/// the line loop placed.
fn placed_after_floats(
    sheet: &str,
    root_css: &str,
    floats: &[&str],
    text: &str,
) -> (Vec<shodo::Line>, Vec<PlacedBlock>) {
    let mut fixture =
        crate::layout::ifc::test_support::sheet_fixture(sheet, root_css, |doc, root| {
            for float_css in floats {
                crate::layout::ifc::test_support::span(doc, root, float_css);
            }
            doc.append_text(root, text);
        });
    layout_single_page(
        with_ahem(&mut fixture.doc),
        &fixture.cascade,
        page_box_800x600(),
    )
    .expect("layout");
    let lines = fixture.doc.nodes[fixture.root]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("lines");
    (lines.lines.to_vec(), lines.placed_blocks.clone())
}

const FLOAT_20X30: &str = "float: left; width: 20px; height: 30px";

/// The block `::after` of `display` styled `css` after a 20x30 left float in
/// a 100px paragraph: the offsets of its line and the border box it was
/// placed in.
fn block_after_float(display: &str, css: &str, root_css: &str) -> (Vec<(f32, f32)>, BoxRect) {
    let (lines, blocks) = placed_after_floats(
        &format!("div::after {{ content: 'XXX'; display: {display}; {css} }}"),
        root_css,
        &[FLOAT_20X30],
        "",
    );
    let [block] = blocks.as_slice() else {
        panic!("one placed block: {blocks:?}")
    };
    let tops = lines.iter().map(|line| line.block_offset());
    (tops.zip(line_starts(&lines)).collect(), block.border_box)
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> BoxRect {
    BoxRect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn a_formatting_root_block_goes_beside_a_float_with_its_lines_at_full_width() {
    // The 30px word fits the 40px box, which fits beside the 20px float.
    assert_eq!(
        block_after_float("flow-root", "width: 40px", TEN_PX),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 40.0, 10.0))
    );
    // An ordinary block of the same size lies under the float, so its line is
    // left with 20px and moves below it.
    assert_eq!(
        block_after_float("block", "width: 40px", TEN_PX),
        (vec![(30.0, 0.0)], rect(0.0, 0.0, 40.0, 40.0))
    );
    // An `auto` width takes the room the float leaves.
    assert_eq!(
        block_after_float("flow-root", "", TEN_PX),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 80.0, 10.0))
    );
    // A scroll container is one too.
    assert_eq!(
        block_after_float("block", "width: 40px; overflow: hidden", TEN_PX),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 40.0, 10.0))
    );
}

#[test]
fn a_formatting_root_block_wider_than_the_room_beside_a_float_goes_below_it() {
    let below = (vec![(30.0, 0.0)], rect(0.0, 30.0, 90.0, 10.0));
    assert_eq!(block_after_float("flow-root", "width: 90px", TEN_PX), below);
    // Its top margin does not collapse with the margins above it, and
    // clearance puts it there as well.
    assert_eq!(
        block_after_float("flow-root", "width: 90px; margin-top: 5px", TEN_PX),
        below
    );
    assert_eq!(
        block_after_float("flow-root", "width: 90px; clear: left", TEN_PX),
        below
    );
    assert_eq!(
        block_after_float("flow-root", "width: 40px; clear: left", TEN_PX),
        (vec![(30.0, 0.0)], rect(0.0, 30.0, 40.0, 10.0))
    );
}

#[test]
fn a_formatting_root_block_takes_the_first_gap_among_floats_that_fits_it() {
    // The 60px and 30px floats leave 10px between them for 10px, then 70px.
    let (lines, blocks) = placed_after_floats(
        "div::after { content: 'XXX'; display: flow-root; width: 40px }",
        TEN_PX,
        &[
            "float: left; width: 60px; height: 10px",
            "float: right; width: 30px; height: 20px",
        ],
        "",
    );
    assert_eq!(
        blocks
            .iter()
            .map(|block| block.border_box)
            .collect::<Vec<_>>(),
        [rect(0.0, 10.0, 40.0, 10.0)]
    );
    assert_eq!(line_starts(&lines), [0.0]);
}

#[test]
fn the_margins_of_a_formatting_root_block_beside_a_float_are_placed_by_the_slot() {
    let left = |css: &str| block_after_float("flow-root", css, TEN_PX).1.x;
    // A margin the float already takes up moves nothing.
    assert_eq!(left("width: 40px; margin-left: 5px"), 20.0);
    assert_eq!(left("width: 40px; margin-left: 30px"), 30.0);
    // `auto` margins share the room beside the float.
    assert_eq!(left("width: 40px; margin: 0 auto"), 40.0);
    assert_eq!(left("width: 40px; margin-left: auto"), 60.0);
    assert_eq!(left("width: 40px; margin-right: auto"), 20.0);
    // Padding and border are inside the width the box takes.
    let (lines, border_box) = block_after_float(
        "flow-root",
        "width: 40px; padding: 0 5px; border-left: 2px solid",
        TEN_PX,
    );
    assert_eq!(border_box, rect(20.0, 0.0, 52.0, 10.0));
    assert_eq!(lines, [(0.0, 27.0)]);
    // A narrow box in a right-to-left paragraph is at its end side.
    assert_eq!(
        block_after_float(
            "flow-root",
            "width: 40px",
            &format!("{TEN_PX}; direction: rtl")
        )
        .1,
        rect(60.0, 0.0, 40.0, 10.0)
    );
}

#[test]
fn the_lines_of_a_formatting_root_block_beside_a_float_are_not_moved_below_it() {
    // A word wider than the box overflows it where the box is, instead of
    // moving below the float.
    assert_eq!(
        block_after_float("flow-root", "width: 20px", TEN_PX),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 20.0, 10.0))
    );
    // Further lines stay in the box once the float ends.
    let (lines, blocks) = placed_after_floats(
        "div::after { content: 'XXX XXX'; display: flow-root; width: 40px }",
        TEN_PX,
        &["float: left; width: 20px; height: 10px"],
        "",
    );
    assert_eq!(line_starts(&lines), [20.0, 20.0]);
    assert_eq!(blocks[0].border_box, rect(20.0, 0.0, 40.0, 20.0));
}

#[test]
fn a_formatting_root_block_before_goes_beside_a_float_on_either_side() {
    let before = |css: &str, float_css: &str| {
        let (lines, blocks) = placed_after_floats(
            &format!("div::before {{ content: 'XXX'; display: flow-root; {css} }}"),
            TEN_PX,
            &[float_css],
            "A",
        );
        (line_starts(&lines), blocks[0].border_box)
    };
    // The float comes after the `::before` in the paragraph, so the box is
    // where it was and the text after it goes beside the float.
    assert_eq!(
        before("width: 40px", FLOAT_20X30),
        ([0.0, 20.0].to_vec(), rect(0.0, 0.0, 40.0, 10.0))
    );
    // A right float takes the room on the end side only.
    let (lines, blocks) = placed_after_floats(
        "div::after { content: 'XXX'; display: flow-root }",
        TEN_PX,
        &["float: right; width: 30px; height: 30px"],
        "",
    );
    assert_eq!(line_starts(&lines), [0.0]);
    assert_eq!(blocks[0].border_box, rect(0.0, 0.0, 70.0, 10.0));
}

#[test]
fn a_formatting_root_block_beside_a_float_resolves_its_width_in_the_room_left() {
    let width = |css: &str| block_after_float("flow-root", css, TEN_PX).1.width;
    // Percentages are of the paragraph, not of the room beside the float.
    assert_eq!(width("width: 50%"), 50.0);
    assert_eq!(
        width("width: 50%; box-sizing: border-box; padding: 0 5px"),
        50.0
    );
    assert_eq!(width("width: 50%; padding: 0 5px"), 60.0);
    // An `auto` width takes the room left, within its minimum and maximum.
    assert_eq!(width("max-width: 50px"), 50.0);
    assert_eq!(width("min-width: 70px"), 80.0);
    // Too wide a minimum width puts the box below the float, where an `auto`
    // width takes the whole paragraph.
    assert_eq!(width("min-width: 90px"), 100.0);
}

/// The block `::before` of `css` before a paragraph that follows a sibling
/// float styled `float_css`: the left edge and top of its border box.
fn before_after_sibling_float(css: &str, float_css: &str) -> (f32, f32) {
    let (mut doc, _, _, root) =
        crate::layout::test_support::ahem_paragraph_beside_floats("A", &[float_css], "");
    let style_element = doc.append_element(Some(root), "style", Some("display:none"));
    doc.append_text(
        style_element,
        format!("div > div:last-child::before {{ content: 'XXX'; display: flow-root; {css} }}"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("lines");
    let [block] = lines.placed_blocks.as_slice() else {
        panic!("one placed block: {:?}", lines.placed_blocks)
    };
    (block.border_box.x, block.border_box.y)
}

#[test]
fn a_float_adjoining_the_margins_above_a_formatting_root_block_moves_with_them() {
    // The float and the margin that escapes above the box go down together,
    // so the box is beside the float, whatever the margin, and the layout
    // settles where it would otherwise move the float and the box in turn.
    for margin in ["0", "10px", "40px", "-10px"] {
        assert_eq!(
            before_after_sibling_float(&format!("width: 40px; margin-top: {margin}"), FLOAT_20X30)
                .0,
            20.0,
            "margin-top: {margin}"
        );
    }
    // A box too wide for the room beside the float goes below it.
    for margin in ["10px", "40px"] {
        assert_eq!(
            before_after_sibling_float(&format!("width: 90px; margin-top: {margin}"), FLOAT_20X30),
            (0.0, 30.0),
            "margin-top: {margin}"
        );
    }
}

/// The border box of a block `::after` styled `css` after `floats`, in a
/// 100px paragraph.
fn block_after_floats(css: &str, floats: &[&str]) -> BoxRect {
    block_with_text_after_floats("XXX", css, floats)
}

/// [`block_after_floats`] for a block `::after` whose content is `text`.
fn block_with_text_after_floats(text: &str, css: &str, floats: &[&str]) -> BoxRect {
    let (_, blocks) = placed_after_floats(
        &format!("div::after {{ content: '{text}'; display: flow-root; {css} }}"),
        TEN_PX,
        floats,
        "",
    );
    let [block] = blocks.as_slice() else {
        panic!("one placed block: {blocks:?}")
    };
    block.border_box
}

/// A 70x10 float at the left and a 40x30 one at the right that sits below it,
/// as they do not fit side by side: 30px of room from y = 0, 60px from y = 10.
const FLOATS_70X10_AND_40X30: [&str; 2] = [
    "float: left; width: 70px; height: 10px",
    "float: right; width: 40px; height: 30px",
];

#[test]
fn a_formatting_root_block_taller_than_its_gap_moves_below_the_float_it_would_overlap() {
    // 20px fit in the 30px beside the first float, but the box goes on for
    // 30px and the right float starts after 10.
    assert_eq!(
        block_after_floats("width: 20px; height: 30px", &FLOATS_70X10_AND_40X30),
        rect(0.0, 10.0, 20.0, 30.0)
    );
    // A box no taller than that gap stays beside the first float.
    assert_eq!(
        block_after_floats("width: 20px; height: 10px", &FLOATS_70X10_AND_40X30),
        rect(70.0, 0.0, 20.0, 10.0)
    );
    // The height counts with its padding and border, and `min-height` and
    // `max-height` bound it.
    assert_eq!(
        block_after_floats(
            "width: 20px; height: 5px; padding: 0 0 6px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(0.0, 10.0, 20.0, 11.0)
    );
    assert_eq!(
        block_after_floats(
            "width: 20px; height: 5px; min-height: 30px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(0.0, 10.0, 20.0, 30.0)
    );
    assert_eq!(
        block_after_floats(
            "width: 20px; height: 30px; max-height: 10px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(70.0, 0.0, 20.0, 10.0)
    );
}

#[test]
fn a_formatting_root_block_of_auto_width_narrows_to_the_room_every_band_it_reaches_shares() {
    // Bands 80px wide from y = 0 and 50px wide from y = 10. A box 15px tall
    // reaches both, so it takes the 50px they share.
    let floats = [
        "float: left; width: 20px; height: 10px",
        "float: left; clear: left; width: 50px; height: 10px",
    ];
    assert_eq!(
        block_after_floats("height: 15px", &floats),
        rect(50.0, 0.0, 50.0, 15.0)
    );
    // Only 10px tall, it stays in the first band.
    assert_eq!(
        block_after_floats("height: 10px", &floats),
        rect(20.0, 0.0, 80.0, 10.0)
    );
}

#[test]
fn a_formatting_root_block_of_auto_height_keeps_clear_of_the_float_its_lines_reach() {
    // Three 10px lines of 20px words fit the 30px beside the first float, but
    // the box goes on for 30px and the right float starts after 10: the
    // height the lines make decides, as a declared 30px does.
    assert_eq!(
        block_with_text_after_floats("XX XX XX", "width: 20px", &FLOATS_70X10_AND_40X30),
        rect(0.0, 10.0, 20.0, 30.0)
    );
    // One line is no taller than that gap and stays beside the first float.
    assert_eq!(
        block_with_text_after_floats("XX", "width: 20px", &FLOATS_70X10_AND_40X30),
        rect(70.0, 0.0, 20.0, 10.0)
    );
    // The box's minimum and maximum height bound the height of its lines.
    assert_eq!(
        block_with_text_after_floats(
            "XX",
            "width: 20px; min-height: 30px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(0.0, 10.0, 20.0, 30.0)
    );
    assert_eq!(
        block_with_text_after_floats(
            "XX XX XX",
            "width: 20px; max-height: 10px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(70.0, 0.0, 20.0, 10.0)
    );
}

#[test]
fn the_lines_of_a_formatting_root_block_are_measured_with_its_text_indent() {
    // 'X X' fits the 30px box on one line, but a 20px indent leaves 10px on
    // the first line, so the box is two lines tall and reaches the right float.
    assert_eq!(
        block_with_text_after_floats("X X", "width: 30px", &FLOATS_70X10_AND_40X30),
        rect(70.0, 0.0, 30.0, 10.0)
    );
    assert_eq!(
        block_with_text_after_floats(
            "X X",
            "width: 30px; text-indent: 20px",
            &FLOATS_70X10_AND_40X30
        ),
        rect(0.0, 10.0, 30.0, 20.0)
    );
}

#[test]
fn a_formatting_root_block_of_auto_height_and_width_settles_on_the_room_its_lines_share() {
    // Bands 80px wide from y = 0 and 50px wide from y = 10. At 80px the words
    // make two lines, which reach the second band, where they make three: the
    // box takes the 50px both bands share and settles there.
    let floats = [
        "float: left; width: 20px; height: 10px",
        "float: left; clear: left; width: 50px; height: 10px",
    ];
    assert_eq!(
        block_with_text_after_floats("XXX XXX XXX", "", &floats),
        rect(50.0, 0.0, 50.0, 30.0)
    );
    // Words that make a single line stay in the first band.
    assert_eq!(
        block_with_text_after_floats("XXX", "", &floats),
        rect(20.0, 0.0, 80.0, 10.0)
    );
}

#[test]
fn a_formatting_root_block_of_very_many_lines_is_measured_in_full() {
    // 30,000 lines of forced breaks, 300,000px in all: far past the gap
    // beside the first float, so the box clears it.
    let breaks = "\\A".repeat(30_000);
    assert_eq!(
        block_with_text_after_floats(
            &breaks,
            "width: 20px; white-space: pre",
            &FLOATS_70X10_AND_40X30
        ),
        rect(0.0, 10.0, 20.0, 300_000.0)
    );
}

#[test]
fn comparisons_need_a_definite_basis_and_vertical_widths_separate_margins() {
    let value = crate::layout::test_support::compared_length("min(30px, calc(10px + 5%))");
    assert_eq!(length_or_auto(&value, None), None);
    assert_eq!(length_or_auto(&value, Some(100.0)), Some(15.0));
    assert!(block("width:20px").separates_margins(100.0, true));
    assert!(!block("width:0;height:0").separates_margins(100.0, true));
}

#[test]
fn container_type_generated_block_starts_an_independent_float_context() {
    assert_eq!(
        block_after_float("block", "width:40px;container-type:normal", TEN_PX),
        (vec![(30.0, 0.0)], rect(0.0, 0.0, 40.0, 40.0))
    );
    for kind in ["inline-size", "size"] {
        assert_eq!(
            block_after_float(
                "block",
                &format!("width:40px;height:10px;container-type:{kind}"),
                TEN_PX
            ),
            (vec![(0.0, 20.0)], rect(20.0, 0.0, 40.0, 10.0)),
            "{kind}"
        );
    }
}

#[test]
fn container_type_generated_empty_block_does_not_collapse_through_its_margins() {
    for kind in ["normal", "inline-size", "size"] {
        let (_, blocks) = placed(
            &format!("div::after {{content:'';display:block;margin:5px;container-type:{kind}}}"),
            TEN_PX,
            "A",
        );
        if kind == "normal" {
            assert!(blocks.is_empty());
        } else {
            assert_eq!(blocks.len(), 1, "{kind}");
            assert_eq!(blocks[0].border_box.y, 15.0);
            assert_eq!(blocks[0].border_box.height, 0.0);
        }
    }
}

#[test]
fn size_containment_sizes_an_auto_height_generated_block_as_if_it_were_empty() {
    // Chromium draws the border box of each of these `::after` boxes after a
    // 20x30 float, and the lines of the box are where they were.
    let normal = rect(0.0, 0.0, 40.0, 40.0);
    for (css, line, expected) in [
        ("width:40px", (30.0, 0.0), normal),
        // The auto height follows no line.
        (
            "width:40px;contain:size",
            (30.0, 0.0),
            rect(0.0, 0.0, 40.0, 0.0),
        ),
        // Inline-size containment leaves the block axis to the content.
        ("width:40px;contain:inline-size", (30.0, 0.0), normal),
        // The empty box has the height `contain-intrinsic-height` states, and
        // its minimum height, padding and border still apply.
        (
            "width:40px;contain:size;contain-intrinsic-height:25px",
            (30.0, 0.0),
            rect(0.0, 0.0, 40.0, 25.0),
        ),
        (
            "width:40px;contain:size;min-height:15px",
            (30.0, 0.0),
            rect(0.0, 0.0, 40.0, 15.0),
        ),
        (
            "width:40px;contain:size;padding:5px",
            (30.0, 5.0),
            rect(0.0, 0.0, 50.0, 10.0),
        ),
        (
            "width:40px;contain:size;box-sizing:border-box;padding:5px",
            (30.0, 5.0),
            rect(0.0, 0.0, 40.0, 10.0),
        ),
        // A height of its own wins over containment.
        (
            "width:40px;contain:size;height:12px",
            (30.0, 0.0),
            rect(0.0, 0.0, 40.0, 12.0),
        ),
    ] {
        assert_eq!(
            block_after_float("block", css, TEN_PX),
            (vec![line], expected),
            "{css}"
        );
    }
}

#[test]
fn a_size_contained_formatting_root_block_goes_beside_the_float_without_its_lines() {
    // The lines of an `auto` height do not push the box below the float: it
    // is set beside it, with no height.
    assert_eq!(
        block_after_float("flow-root", "width:40px;contain:size", TEN_PX),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 40.0, 0.0))
    );
    // A size query container has no height of its own either, along the axes
    // that its containment covers.
    for (kind, height) in [("size", 0.0), ("inline-size", 10.0)] {
        let (_, border_box) = block_after_float(
            "block",
            &format!("width:40px;container-type:{kind}"),
            TEN_PX,
        );
        assert_eq!(border_box.height, height, "{kind}");
    }
    assert_eq!(
        block_after_float(
            "flow-root",
            "width:40px;contain:size;contain-intrinsic-height:25px",
            TEN_PX
        ),
        (vec![(0.0, 20.0)], rect(20.0, 0.0, 40.0, 25.0))
    );
}

#[test]
fn an_empty_size_contained_block_with_an_intrinsic_height_does_not_collapse_through_its_margins() {
    for (css, collapses) in [
        ("contain:size", true),
        ("contain:size;contain-intrinsic-height:4px", false),
    ] {
        let (_, blocks) = placed(
            &format!("div::after {{content:'';display:block;margin:5px;{css}}}"),
            TEN_PX,
            "A",
        );
        assert_eq!(blocks.is_empty(), collapses, "{css}");
    }
}

#[test]
fn size_containment_follows_the_display_and_the_axes_of_the_root() {
    // A display that size containment does not apply to has none.
    assert_eq!(contained("contain:size;display:block"), (true, true));
    assert_eq!(contained("contain:size;display:table"), (false, false));
    // Inline-size containment is on the inline axis of the box's own writing
    // mode.
    assert_eq!(contained("contain:inline-size"), (true, false));
    assert_eq!(
        contained("contain:inline-size;writing-mode:vertical-rl"),
        (false, true)
    );
    // A vertical root lays the box out on its own axes: width and height swap.
    let vertical = block("contain:size;contain-intrinsic-height:7px")
        .on_root_axes(shodo::geometry::WritingMode::VerticalRl, false);
    assert_eq!(vertical.contain_intrinsic, (Some(7.0), None));
    let vertical =
        block("contain:inline-size").on_root_axes(shodo::geometry::WritingMode::VerticalRl, false);
    assert_eq!(vertical.contained, (false, true));
}

/// The axes, as (width, height), in which the generated block styled by `css`
/// is size-contained.
fn contained(css: &str) -> (bool, bool) {
    block(css).contained
}
