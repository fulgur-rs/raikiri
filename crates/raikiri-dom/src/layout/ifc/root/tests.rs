use super::*;
use crate::Document;
use crate::layout::ifc::test_support::{ahem_fonts, block_fixture, sheet_fixture};
use crate::layout::test_support::with_ahem;

#[test]
fn debug_reports_fragment_box_placement_count() {
    let lines = IfcLines {
        extras: Some(Box::new(IfcLinesExtras {
            fragment_box_placements: vec![IfcBoxFragment {
                node_id: 1,
                fragmentainer: 0,
                rect: crate::fragment::FragmentRect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 20.0,
                },
            }],
            ..Default::default()
        })),
        width: 100.0,
        lines: std::sync::Arc::new(Vec::new()),
        object_text_prefixes: Default::default(),
        height: 0.0,
        beside_floats: false,
        below_floats: false,
        external_float_gap: 0.0,
        discarded_float_gap: 0.0,
        escaping_margin: CollapsibleMarginSet::ZERO,
        leading_block_margin: None,
        leading_block_baseline: None,
        first_block_start: None,
        flow_end: 0.0,
        clamp_height_cap: None,
        shifts: Default::default(),
        unfragmented_tail_column: None,
    };

    assert!(format!("{lines:?}").contains("fragment_box_placements: 1"));
}

#[test]
fn a_document_opts_in_explicitly() {
    let mut doc = Document::new();
    assert!(!doc.has_font_collection());
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    assert!(doc.has_font_collection());
}

#[test]
fn a_cloned_document_keeps_its_fonts() {
    let mut doc = Document::new();
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    assert!(doc.clone().has_font_collection());
}

#[test]
fn an_ifc_root_keeps_its_writing_mode_without_lines() {
    for (mode, expected) in [
        ("vertical-rl", shodo::geometry::WritingMode::VerticalRl),
        ("vertical-lr", shodo::geometry::WritingMode::VerticalLr),
    ] {
        let fixture = block_fixture(&format!("writing-mode:{mode}"), |doc, root| {
            doc.append_text(root, "x");
        });
        let projected = crate::layout::ifc::projection::project_ifc(
            &fixture.doc,
            &fixture.cascade,
            fixture.root,
            &mut LayoutContext::new(),
            &ahem_fonts(),
            &Limits::default(),
        )
        .expect("project");
        let root = IfcRoot::new(projected);
        assert_eq!(root.writing_mode, expected, "{mode}");
        assert_eq!(root.without_lines().writing_mode, expected, "{mode}");
    }
}

#[test]
fn with_state_puts_the_state_back() {
    let mut doc = Document::new();
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    let seen = with_state(&mut doc, |state| state.limits.clone());
    assert!(seen.is_some());
    assert!(doc.has_font_collection(), "the state must be restored");
}

#[test]
fn with_state_does_nothing_without_fonts() {
    let mut doc = Document::new();
    assert!(with_state(&mut doc, |_| ()).is_none());
    assert!(!doc.has_font_collection());
}

#[test]
fn a_cloned_document_shares_the_lines_of_its_ifc_roots() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts, page_box_800x600};
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:40px");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    let copy = doc.clone();
    let a = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|r| r.lines.as_ref())
        .expect("lines");
    let b = copy.nodes[root]
        .ifc
        .as_ref()
        .and_then(|r| r.lines.as_ref())
        .expect("lines");
    assert!(std::sync::Arc::ptr_eq(&a.lines, &b.lines));
}

#[test]
fn a_rebreak_that_skips_a_root_keeps_the_same_lines() {
    use crate::layout::test_support::{
        ahem_paragraph_with_atomic, ifc_ahem_fonts, page_box_800x600,
    };
    // A root with a box of its own keeps the lines its box was placed with.
    let (mut doc, cascade, _atomic, root) =
        ahem_paragraph_with_atomic("aa ", "width:10px;height:10px", " bb", "");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    assert!(doc.nodes[root].is_ifc_root());
    let before = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|r| r.lines.as_ref())
        .map(|l| std::sync::Arc::clone(&l.lines))
        .expect("lines");
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 30.0);
    let after = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|r| r.lines.as_ref())
        .expect("lines");
    assert!(std::sync::Arc::ptr_eq(&before, &after.lines));
}

#[test]
fn a_rebreak_keeps_the_lines_of_a_min_content_root() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts, page_box_800x600};
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:min-content");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    assert_eq!(doc.nodes[root].ifc_lines().expect("lines").len(), 3);
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    // The min-content box stays 40px wide, so its text stays on 3 lines.
    assert_eq!(doc.nodes[root].ifc_lines().expect("lines").len(), 3);
}

#[test]
fn line_shifts_match_a_direct_sum_in_and_out_of_line_order() {
    fn direct(entries: &[(usize, f32)], index: usize) -> f32 {
        entries
            .iter()
            .filter(|(first, _)| *first <= index)
            .map(|(_, delta)| delta)
            .sum()
    }
    for entries in [
        vec![],
        vec![(2, 0.1), (2, 0.2), (5, 0.3), (9, 1.0e7)],
        vec![(5, 0.3), (2, 0.1), (9, 1.0e7), (2, 0.2)],
    ] {
        let mut shifts = LineShifts::default();
        for &(first, delta) in &entries {
            shifts.push(first, delta);
        }
        for index in 0..12 {
            assert_eq!(
                shifts.of(index).to_bits(),
                direct(&entries, index).to_bits(),
                "line {index} of {entries:?}"
            );
        }
        let all: f32 = entries.iter().map(|(_, delta)| delta).sum();
        assert_eq!(shifts.total().to_bits(), all.to_bits());
    }
}

/// An empty inline-block `::before` keeps its clamped size when the lines
/// are broken again, and its piece names the inline element it belongs to.
#[test]
fn an_empty_atomic_before_keeps_its_size_through_a_rebreak() {
    use crate::layout::ifc::test_support::{sheet_fixture, span};
    use crate::layout::test_support::page_box_800x600;
    let mut owner = 0;
    let fixture = sheet_fixture(
        "span::before{content:'';display:inline-block;width:30px;height:10px;max-width:20px;min-width:25px}",
        "line-height:10px",
        |doc, root| {
            doc.append_text(root, "aa ");
            owner = span(doc, root, "display:inline");
            doc.append_text(owner, "b");
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    let before =
        crate::generated_content::generated_node_id(owner, raikiri_style::PseudoElem::Before);
    let atomic = doc.nodes[root]
        .ifc_lines()
        .expect("lines")
        .iter()
        .flat_map(|line| line.fragments())
        .find_map(|fragment| match fragment {
            shodo::Fragment::Atomic(atomic) if atomic.node.0 as usize == before => Some(atomic),
            _ => None,
        })
        .expect("the pseudo-element is on a line");
    assert_eq!(atomic.border_rect.inline_size, 25.0);
    let piece = doc.nodes[root]
        .ifc_inline_boxes()
        .expect("pieces")
        .into_iter()
        .find(|piece| piece.node == before)
        .expect("the pseudo-element has a piece");
    assert_eq!(piece.parent, Some(owner));
}

#[test]
fn generated_before_rebreak_uses_its_border_box_content_width() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    use crate::layout::test_support::{page_box_800x600, with_ahem};

    let fixture = sheet_fixture(
        "div::before{content:'aaaa aaaa aaaa aaaa aaaa aaaa'}",
        "width:250px;box-sizing:border-box;border:3px solid;line-height:10px",
        |_, _| {},
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");

    assert_eq!(doc.nodes[root].ifc_lines().expect("lines").len(), 2);
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 400.0);
    assert_eq!(doc.nodes[root].ifc_lines().expect("lines").len(), 2);
}

/// A rebreak of a vertical paragraph keeps an empty inline-block `::before`
/// on its lines, its physical height along the inline axis and its
/// percentage width resolved against the paragraph's physical width.
#[test]
fn an_empty_atomic_before_keeps_its_size_through_a_vertical_rebreak() {
    use crate::layout::ifc::test_support::sheet_fixture;
    use crate::layout::test_support::page_box_800x600;
    let fixture = sheet_fixture(
        "div::before{content:'';display:inline-block;width:50%;height:15px}",
        "line-height:10px;writing-mode:vertical-rl;width:200px;height:200px",
        |doc, root| {
            doc.append_text(root, "aa");
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    let before =
        crate::generated_content::generated_node_id(root, raikiri_style::PseudoElem::Before);
    let atomic = doc.nodes[root]
        .ifc_lines()
        .expect("lines")
        .iter()
        .flat_map(|line| line.fragments())
        .find_map(|fragment| match fragment {
            shodo::Fragment::Atomic(atomic) if atomic.node.0 as usize == before => Some(atomic),
            _ => None,
        })
        .expect("the pseudo-element is on a line");
    assert_eq!(atomic.border_rect.inline_size, 15.0);
    // The percentage width refers to the paragraph's physical width.
    assert_eq!(atomic.border_rect.block_size, 100.0);
}

/// The percentage width of an empty inline-block `::before` in a vertical
/// paragraph sized by its lines is the same after its lines are broken again.
#[test]
fn an_empty_atomic_before_in_an_auto_width_vertical_root_keeps_its_width_through_a_rebreak() {
    use crate::layout::ifc::test_support::sheet_fixture;
    use crate::layout::test_support::page_box_800x600;
    let fixture = sheet_fixture(
        "div::before{content:'';display:inline-block;width:50%;height:15px}",
        "line-height:10px;writing-mode:vertical-rl;height:200px",
        |doc, root| {
            doc.append_text(root, "aa");
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    let before =
        crate::generated_content::generated_node_id(root, raikiri_style::PseudoElem::Before);
    let block_size = |doc: &Document| {
        doc.nodes[root]
            .ifc_lines()
            .expect("lines")
            .iter()
            .flat_map(|line| line.fragments())
            .find_map(|fragment| match fragment {
                shodo::Fragment::Atomic(atomic) if atomic.node.0 as usize == before => {
                    Some(atomic.border_rect.block_size)
                }
                _ => None,
            })
            .expect("the pseudo-element is on a line")
    };
    let laid_out = block_size(&doc);
    crate::layout::relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    assert_eq!(block_size(&doc), laid_out);
}

#[test]
fn relative_offset_index_reads_current_percent_values_and_is_shared_by_copies() {
    let mut owner = 0;
    let fixture = block_fixture("width:100px;height:80px", |doc, root| {
        owner = doc.append_element(
            Some(root),
            "span",
            Some("position:relative;left:10%;top:25%"),
        );
        doc.append_text(owner, "abc");
    });
    let (mut doc, cascade, root_id) = (fixture.doc, fixture.cascade, fixture.root);
    crate::layout::layout_single_page(
        with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let root = doc.nodes[root_id].ifc.as_mut().unwrap();
    let before = root.relative_offset(owner).unwrap();
    root.set_column_placement(Some(Vec::new()), Vec::new());
    root.set_column_placement(None, Vec::new());
    assert_eq!(root.relative_offset(owner), Some(before));
    let copy = root.without_lines();
    assert!(Arc::ptr_eq(
        root.offset_index.as_ref().unwrap(),
        copy.offset_index.as_ref().unwrap()
    ));
    root.containing_width = Some(200.0);
    root.definite_height = Some(160.0);
    root.resolve_percent_offsets(1.0);
    assert_eq!(root.relative_offset(owner), Some((20.0, 40.0)));
    assert_eq!(copy.relative_offset(owner), Some(before));
    assert_eq!(root.clone().relative_offset(owner), Some((20.0, 40.0)));
    assert_eq!(root.relative_offset(usize::MAX), None);
}

#[test]
fn relative_offset_index_keeps_the_first_duplicate_and_skips_empty_allocation() {
    let fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "x");
    });
    let mut projected = crate::layout::ifc::projection::project_ifc(
        &fixture.doc,
        &fixture.cascade,
        fixture.root,
        &mut LayoutContext::new(),
        &ahem_fonts(),
        &Limits::default(),
    )
    .unwrap();
    assert!(projected.meta.offsets.is_empty());
    let empty = IfcRoot::new(
        crate::layout::ifc::projection::project_ifc(
            &fixture.doc,
            &fixture.cascade,
            fixture.root,
            &mut LayoutContext::new(),
            &ahem_fonts(),
            &Limits::default(),
        )
        .unwrap(),
    );
    assert!(empty.offset_index.is_none());
    projected.meta.offsets = vec![(7, (1.0, 2.0)), (7, (8.0, 9.0))];
    assert_eq!(IfcRoot::new(projected).relative_offset(7), Some((1.0, 2.0)));
}

#[test]
fn paragraphs_without_ruby_or_first_letter_share_their_empty_indexes() {
    let mut paragraphs = [0; 2];
    let fixture = block_fixture("width:100px", |doc, root| {
        for paragraph in &mut paragraphs {
            *paragraph = doc.append_element(Some(root), "p", Some("display:block"));
            doc.append_text(*paragraph, "abc");
        }
    });
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    crate::layout::layout_single_page(
        with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let [one, other] = paragraphs.map(|paragraph| doc.nodes[paragraph].ifc.as_ref().unwrap());
    assert!(Arc::ptr_eq(&one.ruby_containers, &other.ruby_containers));
    assert!(Arc::ptr_eq(
        &one.letter_style_index,
        &other.letter_style_index
    ));
}

#[test]
fn a_paragraph_with_a_first_letter_has_an_index_of_its_own() {
    let mut paragraphs = [0; 2];
    let fixture = sheet_fixture(
        ".letter::first-letter{color:green}",
        "width:100px",
        |doc, root| {
            for (index, paragraph) in paragraphs.iter_mut().enumerate() {
                *paragraph = doc.append_element(Some(root), "p", Some("display:block"));
                if index == 0 {
                    let _ = doc.set_element_attribute(*paragraph, "class", "letter");
                }
                doc.append_text(*paragraph, "abc");
            }
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    crate::layout::layout_single_page(
        with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let [one, other] = paragraphs.map(|paragraph| doc.nodes[paragraph].ifc.as_ref().unwrap());
    assert!(
        !one.letter_styles.is_empty(),
        "fixture needs a first letter"
    );
    assert!(!Arc::ptr_eq(
        &one.letter_style_index,
        &other.letter_style_index
    ));
}

#[test]
fn plain_paragraphs_only_keep_extras_while_placed_in_columns() {
    let fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "plain");
    });
    let mut root = IfcRoot::new(
        crate::layout::ifc::projection::project_ifc(
            &fixture.doc,
            &fixture.cascade,
            fixture.root,
            &mut LayoutContext::new(),
            &ahem_fonts(),
            &Limits::default(),
        )
        .unwrap(),
    );
    root.resolve_percent_offsets(100.0);
    root.set_column_placement(None, Vec::new());
    assert!(root.boxes.is_empty());
    assert!(root.extras.is_none());
    root.set_column_placement(Some(Vec::new()), vec![Some((0.0, 12.0))]);
    assert!(root.multicol_fragments.is_some());
    assert!(root.without_lines().extras.is_none());
    let copy = root.clone();
    root.set_column_placement(None, Vec::new());
    assert!(root.extras.is_none());
    assert_eq!(copy.multicol_piece_extents, [Some((0.0, 12.0))]);
}

#[test]
fn lines_keep_committed_empty_ranges_and_only_store_actual_candidates() {
    use crate::layout::protocol::{AxisStaticEdge, AxisStaticPosition, OofCandidate, OofPosition};
    use raikiri_layout_geometry::Point;

    let (mut doc, cascade, root) =
        crate::layout::test_support::ahem_paragraph("abc", "width:100px");
    crate::layout_single_page(
        with_ahem(&mut doc),
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let lines = doc.nodes[root]
        .ifc
        .as_mut()
        .unwrap()
        .lines
        .as_mut()
        .unwrap();
    assert!(lines.extras.is_none());
    assert!(lines.block_boxes.is_empty());
    assert!(lines.fragmentainer_line_ranges.is_none());
    let mut candidates = OofCandidates::new();
    lines.append_candidates(&mut candidates);
    assert!(lines.extras.is_none());

    let axis = AxisStaticPosition::from_edge(0.0, AxisStaticEdge::Start);
    let candidate = OofCandidate {
        node: 1usize.into(),
        order: 0,
        position: OofPosition::Absolute,
        static_position: Point { x: axis, y: axis },
    };
    candidates.push(candidate);
    lines.append_candidates(&mut candidates);
    assert!(candidates.is_empty());
    let mut copy = lines.clone();
    assert_eq!(copy.oof_candidates.take().to_vec(), [candidate]);
    assert_eq!(lines.oof_candidates.to_vec(), [candidate]);
    assert!(copy.extras.take().unwrap().into_storage().is_none());

    let extras = IfcLinesExtras {
        fragmentainer_line_ranges: Some(Vec::new()),
        ..Default::default()
    };
    assert_eq!(
        extras
            .into_storage()
            .unwrap()
            .fragmentainer_line_ranges
            .unwrap()
            .len(),
        0
    );
}
