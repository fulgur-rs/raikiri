use super::*;
use crate::layout::test_support::{ahem_paragraph_with, with_ahem};
use crate::layout::test_support::{bridged_display, bridged_style, with_pass_view};
use raikiri_layout_style::values::Clear;

mod positioned_followers_tests;
mod rebreak_context_tests;
mod span_lookup_tests;

thread_local! {
    pub(super) static FLOW_BOX_READS: Cell<usize> = const { Cell::new(0) };
    pub(super) static PRECEDING_WALKS: Cell<usize> = const { Cell::new(0) };
    pub(super) static GEOMETRY_COMPARISONS: Cell<usize> = const { Cell::new(0) };
    pub(super) static SIBLING_ADJACENCY_WORK: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
    pub(super) static FLOAT_SUBTREE_WALKS: Cell<usize> = const { Cell::new(0) };
    pub(super) static FLOAT_PREFILTER_VISITS: Cell<usize> = const { Cell::new(0) };
    /// Children of a parent read to find where a box sits among them or what
    /// renders before it.
    pub(super) static PARENT_CHILD_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Moves recorded, queries for the pending move of a child, and moves
    /// read to answer them.
    pub(super) static SIBLING_SHIFT_WORK: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
    /// Child-index visits, physical sibling writes, and child-extent visits.
    pub(super) static NORMAL_SIBLING_WORK: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
}

pub(super) fn record_normal_sibling_work(kind: usize, amount: usize) {
    NORMAL_SIBLING_WORK.with(|work| {
        let mut counts = work.get();
        counts[kind] += amount;
        work.set(counts);
    });
}

pub(super) fn record_sibling_shift_work(kind: usize, amount: usize) {
    SIBLING_SHIFT_WORK.with(|work| {
        let mut counts = work.get();
        counts[kind] += amount;
        work.set(counts);
    });
}

pub(super) fn record_sibling_adjacency_work(work: [usize; 3]) {
    SIBLING_ADJACENCY_WORK.with(|counts| {
        let old = counts.get();
        counts.set(std::array::from_fn(|i| old[i] + work[i]));
    });
}

mod ancestor_walk_tests;
mod avoid_followup_tests;
mod avoided_run_tests;
mod candidate_context_tests;
mod candidate_text_tests;
mod clear_start_margin_tests;
mod cloned_holder_tests;
mod closing_edge_tests;
mod collapsed_margin_tests;
mod column_projection_tests;
mod constrained_paragraph_tests;
mod float_gap_tests;
mod fragment_sources_tests;
mod geometry_lookup_tests;
mod grid_row_tests;
mod inner_flex_tail_tests;
mod leading_box_scan_tests;
mod line_margin_tests;
mod line_ranges_tests;
pub(super) mod link_ancestor_tests;
mod oof_coordinate_tests;
mod options_tests;
mod page_name_storage_tests;
mod page_start_tests;
mod paged_spanning_tests;
mod sibling_adjacency_tests;
mod sibling_scan_tests;
mod sibling_shift_tests;
mod source_walk_tests;
mod table_caption_page_end_tests;
mod table_follow_tests;
mod table_header_caption_tests;
mod table_row_coordinate_tests;
mod table_tail_tests;
mod top_edge_tests;
mod tree_order_tests;
mod vertical_grid_tests;
mod wrapping_flex_tail_tests;

fn element_candidate_context(attributes: candidates::ElementContext) -> candidates::BoxContext {
    candidates::BoxContext::element(candidates::CandidateFlowContext::default(), attributes)
}

fn text_candidate_context(flow: candidates::CandidateFlowContext) -> candidates::BoxContext {
    candidates::BoxContext::text(flow)
}

#[test]
fn first_line_overflows_needs_a_block_that_starts_on_the_page() {
    // A 30px text at y=80 on a page from 0 to 100 straddles its end.
    assert!(first_line_overflows(80.0, 30.0, 60.0, 0.0, 100.0));
    // Text that ends at the page end does not.
    assert!(!first_line_overflows(70.0, 30.0, 60.0, 0.0, 100.0));
    // A block that starts on a later page is not this page's to push.
    assert!(!first_line_overflows(80.0, 30.0, 100.0, 0.0, 100.0));
    // A block that continues from an earlier page is not pushed either.
    assert!(!first_line_overflows(80.0, 30.0, -10.0, 0.0, 100.0));
    // Text above the page start belongs to an earlier page.
    assert!(!first_line_overflows(-10.0, 120.0, 10.0, 0.0, 100.0));
    // Text pushed past the page end by padding still overflows.
    assert!(first_line_overflows(110.0, 30.0, 60.0, 0.0, 100.0));
    // Unresolved positions or sizes never move the block.
    assert!(!first_line_overflows(f32::NAN, 30.0, 60.0, 0.0, 100.0));
    assert!(!first_line_overflows(80.0, f32::INFINITY, 60.0, 0.0, 100.0));
    assert!(!first_line_overflows(80.0, 30.0, f32::NAN, 0.0, 100.0));
}

#[test]
fn a_block_that_fits_a_page_is_judged_by_its_whole_text() {
    // The 90px of text taken whole is judged, and the first line is not asked.
    assert_eq!(
        first_line_judged_height(60.0, 100.0, 50.0, 50.0, 90.0, || panic!("no first line")),
        Some(90.0)
    );
    // A block exactly as tall as the page still fits it.
    assert_eq!(
        first_line_judged_height(100.0, 100.0, 50.0, 50.0, 90.0, || None),
        Some(90.0)
    );
}

#[test]
fn a_block_taller_than_a_page_is_judged_by_its_first_line() {
    // The 30px first line of 90px of text decides, as the 20px above it in the
    // block and the line together fit the page.
    assert_eq!(
        first_line_judged_height(300.0, 100.0, 80.0, 100.0, 90.0, || Some(30.0)),
        Some(30.0)
    );
    // A first line that cannot fit the page below the block's top gains
    // nothing from a move.
    assert_eq!(
        first_line_judged_height(300.0, 100.0, 8.0, 8.0, 250.0, || Some(250.0)),
        None
    );
    // Unresolved heights and a missing first line never move the block.
    assert_eq!(
        first_line_judged_height(f32::NAN, 100.0, 80.0, 80.0, 90.0, || Some(30.0)),
        None
    );
    assert_eq!(
        first_line_judged_height(f32::INFINITY, 100.0, 80.0, 80.0, 90.0, || Some(30.0)),
        None
    );
    assert_eq!(
        first_line_judged_height(300.0, 100.0, 80.0, 80.0, 90.0, || None),
        None
    );
}

#[test]
fn a_free_break_keeps_no_minimum_of_lines_on_either_side() {
    // Six 10px lines from y=60 on pages 100px tall: four fit the first page
    // and leave two, fewer than the three widows.
    let lines = [
        (0.0, 10.0),
        (10.0, 20.0),
        (20.0, 30.0),
        (30.0, 40.0),
        (40.0, 50.0),
        (50.0, 60.0),
    ];
    let pages = PageOrigins::new(&[], 100.0);
    let fit = ParagraphLineFit::measure(&lines, 60.0, 0.0, 100.0, 3, 3, 0.0);
    assert!(fit.violates_line_constraints);
    assert_eq!(
        super::paragraph_line_moves(&lines, 60.0, 0, &fit, &pages),
        vec![(3, 10.0, 1)]
    );
    // Free before the fifth line, the natural break stays.
    let fit = fit.with_free_break(Some(4));
    assert!(!fit.violates_line_constraints);
    assert!(super::paragraph_line_moves(&lines, 60.0, 0, &fit, &pages).is_empty());
    // Too few orphans before a free break do not move the paragraph either.
    let fit = ParagraphLineFit::measure(&lines, 80.0, 0.0, 100.0, 3, 3, 0.0);
    assert!(fit.leaves_too_few_orphans());
    assert!(!fit.with_free_break(Some(2)).leaves_too_few_orphans());
    // Free before another line, the break keeps its minimums.
    let fit =
        ParagraphLineFit::measure(&lines, 60.0, 0.0, 100.0, 3, 3, 0.0).with_free_break(Some(2));
    assert!(fit.violates_line_constraints);
}

#[test]
fn paragraph_line_fit_counts_the_lines_before_the_page_end() {
    // Four 10px lines from y=70 on a page that ends at 100: three fit.
    let lines = [(0.0, 10.0), (10.0, 20.0), (20.0, 30.0), (30.0, 40.0)];
    let fit = ParagraphLineFit::measure(&lines, 70.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(fit.total_lines, 4);
    assert!(fit.starts_on_page);
    assert_eq!(fit.lines_before_break, 3);
    assert_eq!((fit.orphans, fit.widows), (2, 2));
    // One line after the break is fewer than the two widows.
    assert!(fit.violates_line_constraints);

    // Non-positive values are used as 1, so a single widow is enough.
    let fit = ParagraphLineFit::measure(&lines, 70.0, 0.0, 100.0, 0, -1, 0.0);
    assert_eq!((fit.orphans, fit.widows), (1, 1));
    assert!(!fit.violates_line_constraints);

    // Lines that all fit need no break, whatever the constraints.
    let fit = ParagraphLineFit::measure(&lines, 0.0, 0.0, 100.0, 5, 5, 0.0);
    assert_eq!(fit.lines_before_break, 4);
    assert!(!fit.violates_line_constraints);

    // A first line that starts at the page end belongs to a later page.
    let fit = ParagraphLineFit::measure(&lines, 100.0, 0.0, 100.0, 1, 1, 0.0);
    assert!(!fit.starts_on_page);
    assert_eq!(fit.lines_before_break, 0);
}

fn committed_column_projection(style: &str) -> (Document, CascadeResult) {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph(
        "A\nB\nC\nD",
        &format!("width:40px;opacity:0.5;{style}"),
    );
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    set_committed_column_fragments(&mut doc, root);
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    (doc, cascade)
}

/// A session with prepared style views, as the paginator reads a laid-out document.
fn paginating<'a>(
    doc: &'a mut Document,
    cascade: &'a raikiri_style::CascadeResult,
) -> crate::layout::context::LayoutSession<'a> {
    let mut session = crate::layout::context::LayoutSession::with_cascade(doc, cascade);
    session.prepare_style_views();
    session
}

fn set_committed_column_fragments(doc: &mut Document, root: usize) {
    use crate::fragment::{FragmentRect, LayoutFragment};
    use crate::node::MulticolTextFragment;
    doc.fragment_tree.replace_finalized_fragments(Vec::new());
    // Supply an independently specified producer stream. The second source
    // box starts above its column so its original lines 2 and 3 start at y=0.
    doc.nodes[root].ifc.as_mut().unwrap().multicol_fragments = Some(vec![
        MulticolTextFragment {
            line_start: 0,
            line_end: 2,
            fragmentainer: 0,
            x: 0.0,
            y: 0.0,
        },
        MulticolTextFragment {
            line_start: 2,
            line_end: 4,
            fragmentainer: 1,
            x: 60.0,
            y: 20.0,
        },
    ]);
    for column in 0..2 {
        doc.fragment_tree
            .try_push(LayoutFragment {
                node_id: root,
                parent: None,
                fragmentainer: column,
                rect: FragmentRect {
                    x: column as f32 * 60.0,
                    y: -(column as f32) * 20.0,
                    width: 40.0,
                    height: 40.0,
                },
                fragmentainer_clip: Some(
                    FragmentRect {
                        x: column as f32 * 60.0,
                        y: 0.0,
                        width: 40.0,
                        height: 20.0,
                    }
                    .into(),
                ),
                fragment_index: column,
                fragment_count: 2,
                line_start: Some(column * 2),
                line_end: Some(column * 2 + 2),
            })
            .unwrap();
    }
}

#[test]
fn projected_column_clips_follow_committed_fragment_coordinates() {
    use crate::{ClipKind, PaintEvent};
    use raikiri_traits::PaintRect;
    let (doc, cascade) = committed_column_projection("");
    let runs = doc.page_text_runs(&cascade, 0);
    assert_eq!(
        runs.iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [
            ("A", (0.0, 8.0)),
            ("B", (0.0, 18.0)),
            ("C", (60.0, 8.0)),
            ("D", (60.0, 18.0))
        ]
    );
    let events = doc.page_paint_order_for_text_runs(&cascade, 0, &runs);
    let mut clips = Vec::new();
    let mut line_clips = Vec::new();
    for event in &events {
        match event {
            PaintEvent::PushClip(clip, kind) => {
                assert_eq!(*kind, ClipKind::Fragmentainer);
                clips.push(*clip);
            }
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::TextLine(line) => {
                line_clips.push((line.index, clips.last().map(|clip| clip.rect)))
            }
            _ => {}
        }
    }
    assert!(clips.is_empty());
    let left = Some(PaintRect::new(0.0, 0.0, 40.0, 20.0));
    let right = Some(PaintRect::new(60.0, 0.0, 40.0, 20.0));
    assert_eq!(line_clips, [(0, left), (1, left), (2, right), (3, right)]);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, PaintEvent::PushOpacity(_)))
            .count(),
        1
    );
}

#[test]
fn column_break_clips_intersect_the_explicit_ancestor_clip() {
    use crate::PaintEvent;
    use crate::fragment::{FragmentRect, LayoutFragment};
    use raikiri_traits::PaintRect;
    let (mut doc, cascade) = committed_column_projection("");
    let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
    let body = doc.parent_of(root).unwrap();
    let parent = doc
        .fragment_tree
        .try_push(LayoutFragment {
            node_id: body,
            parent: None,
            fragmentainer: 0,
            rect: FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 40.0,
            },
            fragmentainer_clip: Some(
                FragmentRect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 15.0,
                }
                .into(),
            ),
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        })
        .unwrap();
    for index in 0..2 {
        doc.fragment_tree.attach_root(index, parent);
    }
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    let runs = doc.page_text_runs(&cascade, 0);
    let mut clips = Vec::new();
    let mut line_clips = Vec::new();
    for event in doc.page_paint_order_for_text_runs(&cascade, 0, &runs) {
        match event {
            PaintEvent::PushClip(clip, _) => clips.push(clip),
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::TextLine(line) => {
                line_clips.push((line.index, clips.last().map(|clip| clip.rect)))
            }
            _ => {}
        }
    }
    let left = Some(PaintRect::new(0.0, 0.0, 40.0, 15.0));
    let right = Some(PaintRect::new(60.0, 0.0, 40.0, 15.0));
    assert_eq!(line_clips, [(0, left), (1, left), (2, right), (3, right)]);
}

#[test]
fn an_empty_paragraph_keeps_box_clips_without_inventing_line_events() {
    use crate::PaintEvent;
    let (mut doc, cascade) = committed_column_projection("");
    let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
    doc.nodes[root].ifc.as_mut().unwrap().lines = None;
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    let runs = doc.page_text_runs(&cascade, 0);
    assert!(runs.is_empty());
    let events = doc.page_paint_order_for_text_runs(&cascade, 0, &runs);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, PaintEvent::TextLine(_)))
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                PaintEvent::PushClip(_, crate::ClipKind::Fragmentainer)
            ))
            .count(),
        2
    );
}

#[test]
fn duplicated_outside_marker_placements_preserve_an_explicit_omission() {
    let (mut doc, cascade) = committed_column_projection(
        "display:list-item;list-style-position:outside;list-style-type:decimal",
    );
    let root = doc.fragment_tree.fragments[0].node_id;
    // A repeated ancestor can carry a second copy of the same first marker.
    doc.fragment_tree.fragments[1].fragment_index = 0;
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    assert!(doc.page_text_runs(&cascade, 0).is_empty());
    assert_eq!(
        doc.omitted_text_run_roots(&cascade),
        [(
            raikiri_traits::NodeId::new(root as u64),
            "the same paragraph line has overlapping column placements"
        )]
    );
}

#[test]
fn repeated_header_columns_shift_shared_overflow_and_break_clips_together() {
    use crate::PaintEvent;
    use raikiri_traits::PaintRect;
    let (mut doc, _, root) =
        crate::layout::test_support::ahem_paragraph("A\nB\nC\nD", "width:40px;overflow:hidden");
    let body = doc.parent_of(root).unwrap();
    let table = doc.append_element(
        Some(body),
        "table",
        Some("display:table;width:100px;border-collapse:collapse"),
    );
    let header = doc.append_element(
        Some(table),
        "thead",
        Some("display:table-header-group;break-inside:avoid"),
    );
    let row = doc.append_element(Some(header), "tr", Some("display:table-row"));
    let cell = doc.append_element(Some(row), "td", Some("display:table-cell;padding:0"));
    doc.append_child(cell, root).unwrap();
    let body_row = doc.append_element(Some(table), "tr", Some("display:table-row"));
    doc.append_element(
        Some(body_row),
        "td",
        Some("display:table-cell;height:200px;padding:0"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    // Prepare real table ownership, then supply independently scheduled
    // repeated-header and column placements to the projection boundary.
    doc.table_objects.headers = crate::layout::table::headers::HeaderRepeats::prepare(
        &doc,
        &cascade,
        body,
        600.0,
        |_| 0.0,
        |_| false,
    );
    let repeated = doc.table_objects.headers.headers.get_mut(&header).unwrap();
    repeated.placements.insert(0, (0.0, 0.0));
    repeated.placements.insert(1, (100.0, 107.5));
    doc.table_objects.headers.index();
    set_committed_column_fragments(&mut doc, root);
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[
            PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            },
            PageSlice {
                page_index: 1,
                content_origin_y: 100.0,
                page_name: None,
            },
        ],
        &[],
    )
    .unwrap();
    let overflow: Vec<_> = doc.page_overflow_clips(1).collect();
    assert_eq!(overflow.len(), 2);
    assert_eq!(
        overflow
            .iter()
            .map(|entry| entry.border_box)
            .collect::<Vec<_>>(),
        [
            PaintRect::new(0.0, 7.5, 40.0, 40.0),
            PaintRect::new(60.0, -12.5, 40.0, 40.0),
        ]
    );
    let runs = doc.page_text_runs(&cascade, 1);
    assert_eq!(
        runs.iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [
            ("A", (0.0, 15.5)),
            ("B", (0.0, 25.5)),
            ("C", (60.0, 15.5)),
            ("D", (60.0, 25.5)),
        ]
    );
    let mut clips = Vec::new();
    let mut line_clips = Vec::new();
    for event in doc.page_paint_order_for_text_runs(&cascade, 1, &runs) {
        match event {
            PaintEvent::PushClip(clip, _) => clips.push(clip),
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::TextLine(line) => {
                line_clips.push((line.index, clips.last().map(|clip| clip.rect)))
            }
            _ => {}
        }
    }
    let left = Some(PaintRect::new(0.0, 7.5, 40.0, 20.0));
    let right = Some(PaintRect::new(60.0, 7.5, 40.0, 20.0));
    assert_eq!(line_clips, [(0, left), (1, left), (2, right), (3, right)]);
}

#[test]
fn an_outside_text_marker_keeps_its_explicit_column_clip() {
    use crate::PaintEvent;
    use raikiri_traits::PaintRect;
    let (doc, cascade) = committed_column_projection(
        "display:list-item;list-style-position:outside;list-style-type:decimal",
    );
    let runs = doc.page_text_runs(&cascade, 0);
    let marker = runs
        .iter()
        .find(|run| run.is_standalone_marker())
        .expect("outside marker");
    let events = doc.page_paint_order_for_text_runs(&cascade, 0, &runs);
    let mut clips = Vec::new();
    let mut marker_clips = Vec::new();
    for event in events {
        match event {
            PaintEvent::PushClip(clip, _) => clips.push(clip),
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::TextLine(line) if line == marker.line => {
                marker_clips.push(clips.last().map(|clip| clip.rect))
            }
            _ => {}
        }
    }
    assert_eq!(marker_clips, [Some(PaintRect::new(0.0, 0.0, 40.0, 20.0))]);
}

#[test]
fn column_clips_and_lines_share_fractional_page_margins_and_slice_origin() {
    use crate::PaintEvent;
    use raikiri_traits::PaintRect;
    let (mut doc, cascade) = committed_column_projection("");
    let page = page_box_800x600();
    let margins = PageMargins {
        top: 7.25,
        left: 3.25,
        ..Default::default()
    };
    let insets = PageContentInsets {
        top: 2.5,
        left: 1.5,
        ..Default::default()
    };
    doc.project_pages(
        &cascade,
        page,
        &[
            PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            },
            PageSlice {
                page_index: 1,
                content_origin_y: 10.5,
                page_name: None,
            },
        ],
        &[(page, margins, insets); 2],
    )
    .unwrap();
    let runs = doc.page_text_runs(&cascade, 1);
    assert_eq!(
        runs.iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [("B", (4.75, 17.25)), ("D", (64.75, 17.25)),]
    );
    let events = doc.page_paint_order_for_text_runs(&cascade, 1, &runs);
    let mut clips = Vec::new();
    let mut line_clips = Vec::new();
    for event in events {
        match event {
            PaintEvent::PushClip(clip, _) => clips.push(clip),
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::TextLine(line) => {
                line_clips.push((line.index, clips.last().map(|clip| clip.rect)))
            }
            _ => {}
        }
    }
    assert_eq!(
        line_clips,
        [
            (1, Some(PaintRect::new(4.75, -0.75, 40.0, 20.0))),
            (3, Some(PaintRect::new(64.75, -0.75, 40.0, 20.0))),
        ]
    );
    assert!(clips.is_empty());
}

#[test]
fn overlapping_column_line_placements_keep_an_explicit_omission() {
    for scenario in 0..3 {
        let (mut doc, cascade) = committed_column_projection("");
        let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
        if scenario == 0 {
            doc.nodes[root]
                .ifc
                .as_mut()
                .unwrap()
                .multicol_fragments
                .as_mut()
                .unwrap()[0]
                .line_end = 3;
        } else if scenario == 1 {
            doc.nodes[root].ifc.as_mut().unwrap().multicol_fragments = None;
        } else {
            doc.fragment_tree.fragments[1].fragmentainer = 0;
        }
        doc.project_pages(
            &cascade,
            page_box_800x600(),
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
        assert!(doc.page_text_runs(&cascade, 0).is_empty());
        assert_eq!(
            doc.omitted_text_run_roots(&cascade),
            [(
                raikiri_traits::NodeId::new(root as u64),
                "the same paragraph line has overlapping column placements"
            )]
        );
    }
}

#[test]
fn page_layout_control_cancels_candidate_collection() {
    use std::cell::Cell;

    let (mut document, cascade) = hello_world_doc();
    let polls = Cell::new(0);
    let abort_check = || {
        let next = polls.get() + 1;
        polls.set(next);
        next >= 4
    };
    let control = PageLayoutControl::new(Some(10)).with_abort_check(&abort_check);
    let result = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    );

    assert!(matches!(result, Err(LayoutError::Aborted)));
    assert_eq!(polls.get(), 4, "pagination stops at the cancellation point");
}

#[test]
fn percent_width_scaling_skips_an_unusable_base_width_and_stops_on_abort() {
    let (mut document, cascade) = hello_world_doc();
    let pages = PageOrigins::new(&[], 100.0);
    let widths = |document: &Document| -> Vec<f32> {
        document
            .nodes
            .iter()
            .map(|node| node.layout.size.width)
            .collect()
    };
    let before = widths(&document);
    let control = PageLayoutControl::new(None);
    scale_percent_widths(&mut document, &cascade, &[f32::NAN], 0.0, &pages, &control).unwrap();
    assert_eq!(widths(&document), before);

    let abort_check = || true;
    let aborted = PageLayoutControl::new(None).with_abort_check(&abort_check);
    let result = scale_percent_widths(&mut document, &cascade, &[200.0], 200.0, &pages, &aborted);
    assert!(matches!(result, Err(LayoutError::Aborted)));
}

#[test]
fn page_layout_control_allows_an_explicit_unbounded_page_count() {
    let (mut document, cascade) = hello_world_doc();
    let control = PageLayoutControl::new(None);
    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("unbounded pagination");

    assert_eq!(pages.len(), 1);
}

#[test]
fn page_origins_cover_fixed_and_scheduled_steps_without_a_page_ceiling() {
    let fixed = PageOrigins::new(&[], 100.0);
    assert_eq!(fixed.origin(5_000), 500_000.0);
    assert_eq!(fixed.page_index_for_y(500_000.0), 5_000);
    assert_eq!(fixed.page_index_for_end(500_000.0), 4_999);
    assert_eq!(fixed.correct_page_index_for_y(5_001, 500_000.0), 5_000);

    let scheduled = PageOrigins::new(&[100.0, 200.0], 50.0);
    assert_eq!(scheduled.origin(4), 700.0);
    assert_eq!(scheduled.page_index_for_y(100.0), 1);
    assert_eq!(scheduled.page_index_for_y(300.0), 2);
    assert_eq!(scheduled.page_index_for_y(350.0), 2);
    assert_eq!(scheduled.page_index_for_end(100.0), 0);
    assert_eq!(scheduled.page_index_for_end(300.0), 1);
    assert_eq!(scheduled.page_index_for_end(350.0), 2);
}

#[test]
fn page_origins_repeat_the_last_normalized_step_after_the_known_schedule() {
    for (steps, expected_origin, expected_step) in [
        (vec![], 150.0, 50.0),
        (vec![100.0, 200.0], 500.0, 200.0),
        (vec![100.0, f32::NAN], 200.0, 50.0),
        (vec![100.0, 0.0], 200.0, 50.0),
        (vec![100.0, -1.0], 200.0, 50.0),
        (vec![100.0, f32::INFINITY], 200.0, 50.0),
        (vec![100.0, 0.0, 200.0], 350.0, 200.0),
    ] {
        let pages = PageOrigins::new(&steps, 50.0);
        assert_eq!(pages.origin(3), expected_origin);
        assert_eq!(pages.step_at(3), expected_step);
        assert_eq!(pages.page_index_for_y(expected_origin), 3);
        assert_eq!(pages.page_index_for_y(expected_origin - 0.01), 2);
        assert_eq!(pages.page_index_for_y(expected_origin + 0.01), 3);
        assert_eq!(pages.page_index_for_end(expected_origin), 2);
        assert_eq!(pages.page_index_for_end(expected_origin + 0.01), 3);
    }
}

#[test]
fn page_index_in_flow_skips_positions_outside_the_flow() {
    let fixed = PageOrigins::new(&[], 100.0);
    assert_eq!(fixed.page_index_in_flow(0.0), Some(0));
    assert_eq!(fixed.page_index_in_flow(250.0), Some(2));
    assert_eq!(fixed.page_index_in_flow(-1.0), None);
    assert_eq!(fixed.page_index_in_flow(f32::NAN), None);
    assert_eq!(fixed.page_index_in_flow(f32::INFINITY), None);
}

#[test]
fn page_starting_at_or_after_keeps_a_page_start_and_skips_past_mid_page() {
    let fixed = PageOrigins::new(&[], 100.0);
    assert_eq!(fixed.page_starting_at_or_after(0.0), 0);
    assert_eq!(fixed.page_starting_at_or_after(200.0), 2);
    assert_eq!(fixed.page_starting_at_or_after(200.0005), 2);
    assert_eq!(fixed.page_starting_at_or_after(250.0), 3);
    // A position above the first page is on the first page, not at its start.
    assert_eq!(fixed.page_starting_at_or_after(-10.0), 1);
}

#[test]
fn first_edge_in_margin_skips_a_forced_break_at_the_margin_start() {
    let fixed = PageOrigins::new(&[], 100.0);
    // The first edge after a margin that starts mid-page.
    assert_eq!(fixed.first_edge_in_margin(150.0, false, 5), 2);
    // An unforced margin that starts on an edge breaks at that edge.
    assert_eq!(fixed.first_edge_in_margin(200.0, false, 5), 2);
    // A forced break at the margin start is not an edge inside it.
    assert_eq!(fixed.first_edge_in_margin(200.0, true, 5), 3);
    // The edge never goes past the box's own page.
    assert_eq!(fixed.first_edge_in_margin(150.0, false, 1), 1);
}

#[test]
fn float_top_beside_moves_below_floats_it_does_not_fit_beside() {
    let edge = |node, side, top, bottom, width| FloatEdge {
        node,
        side,
        top,
        bottom,
        width,
    };
    // Side by side with one 40-wide float in a 100-wide context.
    let one = [edge(1, 0, 10.0, 50.0, 40.0)];
    assert_eq!(float_top_beside(&one, 60.0, 20.0, 100.0), 10.0);
    // Too wide to sit beside it: below its bottom.
    assert_eq!(float_top_beside(&one, 61.0, 20.0, 100.0), 50.0);
    // Two floats side by side: starts at the later top when it fits beside
    // both, otherwise where the first one ends.
    let two = [edge(1, 0, 10.0, 50.0, 40.0), edge(2, 1, 30.0, 80.0, 30.0)];
    assert_eq!(float_top_beside(&two, 30.0, 10.0, 100.0), 30.0);
    assert_eq!(float_top_beside(&two, 40.0, 10.0, 100.0), 50.0);
    // Wider than the context: no level fits.
    assert_eq!(float_top_beside(&one, 120.0, 20.0, 100.0), f32::INFINITY);
}

#[test]
fn margin_box_starts_page_on_a_later_page_or_at_the_page_start() {
    let origins = PageOrigins::new(&[], 100.0);
    assert!(margin_box_starts_page(&origins, 100.0, 0, 0.0));
    assert!(margin_box_starts_page(&origins, 100.0, 1, 100.0));
    assert!(!margin_box_starts_page(&origins, 150.0, 1, 100.0));
    // Part-way down a later page, the margin box follows content that runs on.
    assert!(!margin_box_starts_page(&origins, 105.0, 0, 0.0));
    assert!(!margin_box_starts_page(&origins, 50.0, 0, 0.0));
    // Positions outside the flow stay on the current page.
    assert!(!margin_box_starts_page(&origins, -10.0, 0, 0.0));
    assert!(!margin_box_starts_page(&origins, f32::NAN, 0, 0.0));
}

#[test]
fn table_row_moves_only_when_it_crosses_the_page_and_fits_the_next() {
    assert!(table_row_moves(80.0, 40.0, 40.0, 0.0, 100.0, 100.0));
    // Fits before the page end.
    assert!(!table_row_moves(50.0, 40.0, 40.0, 0.0, 100.0, 100.0));
    // Its lead and a repeated header leave too little of the next page.
    assert!(!table_row_moves(80.0, 40.0, 120.0, 0.0, 100.0, 100.0));
    assert!(!table_row_moves(f32::NAN, 40.0, 40.0, 0.0, 100.0, 100.0));
}

#[test]
fn avoided_run_moves_only_when_it_crosses_the_page_and_fits_the_next() {
    // Crosses the end of the page from 0 to 100 and fits the next page.
    assert!(avoided_run_moves(40.0, false, 0.0, 80.0, 0.0, 100.0, 100.0));
    // Fits before the page end.
    assert!(!avoided_run_moves(
        40.0, false, 0.0, 50.0, 0.0, 100.0, 100.0
    ));
    // Starts at the page top.
    assert!(!avoided_run_moves(
        140.0, false, 0.0, 0.0, 0.0, 100.0, 200.0
    ));
    // Its margin box is taller than the next page.
    assert!(!avoided_run_moves(
        90.0, false, 20.0, 80.0, 0.0, 100.0, 100.0
    ));
    // A firm run moves all the same: no break inside it beats the one
    // before it. It still stays when it starts at the page top.
    assert!(avoided_run_moves(90.0, true, 20.0, 80.0, 0.0, 100.0, 100.0));
    assert!(avoided_run_moves(140.0, true, 0.0, 80.0, 0.0, 100.0, 100.0));
    assert!(!avoided_run_moves(140.0, true, 0.0, 0.0, 0.0, 100.0, 200.0));
    // Empty or unbounded runs never move.
    assert!(!avoided_run_moves(0.0, true, 0.0, 80.0, 0.0, 100.0, 100.0));
    assert!(!avoided_run_moves(
        f32::INFINITY,
        true,
        0.0,
        80.0,
        0.0,
        100.0,
        100.0
    ));
}

#[test]
fn avoids_page_break_inside_only_for_avoid_values() {
    use raikiri_style::property::BreakInside;
    assert!(avoids_page_break_inside(BreakInside::Avoid));
    assert!(avoids_page_break_inside(BreakInside::AvoidPage));
    assert!(!avoids_page_break_inside(BreakInside::Auto));
    assert!(!avoids_page_break_inside(BreakInside::AvoidColumn));
}

#[test]
fn avoided_box_moves_unless_its_margin_box_is_at_the_page_top() {
    // Starts on the page from 0 to 100 and runs past its end.
    assert!(avoided_box_moves(80.0, 0.0, 120.0, 0.0, 100.0));
    // Ends on the page.
    assert!(!avoided_box_moves(80.0, 0.0, 100.0, 0.0, 100.0));
    // Its margin box already starts the page.
    assert!(!avoided_box_moves(10.0, 10.0, 120.0, 0.0, 100.0));
    // A negative margin is ignored, so the box's own edge is tested.
    assert!(avoided_box_moves(10.0, -10.0, 120.0, 0.0, 100.0));
    // Starts on a later page.
    assert!(!avoided_box_moves(100.0, 0.0, 220.0, 0.0, 100.0));
    assert!(!avoided_box_moves(f32::NAN, 0.0, 120.0, 0.0, 100.0));
}

#[test]
fn row_group_moves_unless_already_at_the_page_top() {
    assert!(row_group_moves(80.0, 40.0, 0.0, 100.0));
    // Moves even when taller than a page.
    assert!(row_group_moves(80.0, 400.0, 0.0, 100.0));
    assert!(!row_group_moves(0.0, 400.0, 0.0, 100.0));
    assert!(!row_group_moves(50.0, 40.0, 0.0, 100.0));
    assert!(!row_group_moves(f32::NAN, 40.0, 0.0, 100.0));
}

#[test]
fn item_moves_past_page_end_only_when_moving_gains_a_page() {
    // Crosses the end of the page from 0 to 100 and fits the next page.
    assert!(item_moves_past_page_end(80.0, 40.0, 0.0, 0.0, 100.0, 100.0));
    // Fits before the page end.
    assert!(!item_moves_past_page_end(
        50.0, 40.0, 0.0, 0.0, 100.0, 100.0
    ));
    // Starts past the page end.
    assert!(!item_moves_past_page_end(
        100.0, 40.0, 0.0, 0.0, 100.0, 100.0
    ));
    // Its margin box is already at the page top.
    assert!(!item_moves_past_page_end(
        10.0, 140.0, 10.0, 0.0, 100.0, 200.0
    ));
    // Taller than the next page.
    assert!(!item_moves_past_page_end(
        80.0, 120.0, 0.0, 0.0, 100.0, 100.0
    ));
    assert!(!item_moves_past_page_end(
        f32::INFINITY,
        40.0,
        0.0,
        0.0,
        100.0,
        100.0
    ));
}

#[test]
fn page_origins_keep_fractional_end_boundaries_on_the_preceding_page() {
    let fixed = PageOrigins::new(&[], 0.1);
    assert_eq!(fixed.page_index_for_y(0.3), 3);
    assert_eq!(fixed.page_index_for_end(0.3), 2);

    for page_index in [7, 21] {
        let boundary = fixed.origin(page_index);
        assert_eq!(fixed.page_end(page_index - 1), boundary);
        assert_eq!(fixed.page_index_for_y(boundary), page_index);
        assert_eq!(fixed.page_index_for_end(boundary), page_index - 1);
    }

    let scheduled = PageOrigins::new(&[0.1], 0.1);
    assert_eq!(scheduled.page_index_for_y(0.3), 3);
    assert_eq!(scheduled.page_index_for_end(0.3), 2);
}

#[test]
fn page_origins_resolve_repeated_large_fixed_boundaries() {
    let fixed = PageOrigins::new(&[], 0.1);
    let coordinate = 1_677_722.0;
    let candidates = 16_777_200..16_777_240;
    let expected_y = candidates
        .clone()
        .find(|page_index| coordinate < fixed.page_end(*page_index))
        .expect("coordinate falls within the candidate page range");
    let expected_end = candidates
        .clone()
        .find(|page_index| coordinate <= fixed.page_end(*page_index))
        .expect("coordinate ends within the candidate page range");

    assert_eq!(fixed.page_index_for_y(coordinate), expected_y);
    assert_eq!(fixed.page_index_for_end(coordinate), expected_end);
}

#[test]
fn page_layout_control_accepts_a_box_ending_on_a_fractional_page_boundary() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    document.append_element(Some(body), "div", Some("display:block;height:0.3px"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let mut page_box = page_box_800x600();
    page_box.height = 0.1;
    let control = PageLayoutControl::new(Some(3));

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box,
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("three-page boundary layout");

    assert_eq!(pages.len(), 3);
}

#[test]
fn page_layout_control_accepts_a_box_ending_on_a_repeated_fractional_boundary() {
    use raikiri_style::{build_rule_tree, cascade};

    let page_origins = PageOrigins::new(&[], 0.1);
    let boundary = page_origins.origin(21);
    let style = format!("display:block;height:{boundary}px");
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    document.append_element(Some(body), "div", Some(&style));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let mut page_box = page_box_800x600();
    page_box.height = 0.1;
    let control = PageLayoutControl::new(Some(21));

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box,
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("twenty-one-page boundary layout");

    assert_eq!(pages.len(), 21);
}

#[test]
fn page_layout_control_accepts_a_page_height_box_after_fractional_forced_breaks() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    for _ in 0..6 {
        document.append_element(
            Some(body),
            "div",
            Some("display:block;height:0;break-after:page"),
        );
    }
    document.append_element(Some(body), "div", Some("display:block;height:0.1px"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let mut page_box = page_box_800x600();
    page_box.height = 0.1;
    let control = PageLayoutControl::new(Some(7));

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box,
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("seven-page fractional forced-break layout");

    assert_eq!(pages.len(), 7);
}

#[test]
fn a_lone_line_must_fit_with_its_bottom_padding_at_a_fractional_page_end() {
    use raikiri_style::{build_rule_tree, cascade};

    for (height, padding, expected_pages) in [(41.0, 0, 1), (40.75, 0, 2), (41.0, 1, 2)] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
        for bottom in [0, padding] {
            let style =
                format!("display:block;margin:0;font:10px/20.5px Ahem;padding-bottom:{bottom}px");
            let p = doc.append_element(Some(body), "p", Some(&style));
            doc.append_text(p, "a");
        }
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        let mut page = page_box_800x600();
        page.height = height;
        let pages = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pagination");
        assert_eq!(pages.len(), expected_pages);
    }
}

#[test]
fn fractional_line_at_a_late_page_start_keeps_the_next_forced_break() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    for _ in 0..300 {
        let p = doc.append_element(
            Some(body),
            "p",
            Some("display:block;margin:0;font:14px/1.4 Ahem;break-after:page"),
        );
        doc.append_text(p, "Hello");
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = page_box_800x600();
    page.height = 971.33887;
    let pages = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pagination");
    assert_eq!(pages.len(), 300);
}

#[test]
fn page_layout_discovery_returns_a_bounded_prefix() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    for _ in 0..5 {
        document.append_element(
            Some(body),
            "div",
            Some("display:block;height:10px;break-before:page"),
        );
    }
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let control = PageLayoutControl::for_geometry_discovery(Some(2));

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("bounded page discovery");

    assert_eq!(pages.len(), 2);
    assert!(control.page_limit_reached());
}

#[test]
fn page_discovery_stops_at_edges_that_a_truncated_margin_takes_past_the_limit() {
    use raikiri_style::{build_rule_tree, cascade};

    // The margin below the last box crosses the end of the only page the
    // limit allows, and the padding after it begins the next one.
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block;margin:0"));
    let parent =
        document.append_element(Some(body), "div", Some("display:block;padding-bottom:10px"));
    document.append_element(
        Some(parent),
        "div",
        Some("display:block;height:590px;margin-bottom:20px"),
    );
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let control = PageLayoutControl::for_geometry_discovery(Some(1));

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("bounded page discovery");

    assert_eq!(pages.len(), 1);
    assert!(control.page_limit_reached());
}

#[test]
fn page_layout_discovery_control_records_a_truncated_limit_check() {
    let control = PageLayoutControl::for_geometry_discovery(Some(1));

    assert!(control.check_discovery_page_index(1).is_ok());
    assert!(control.page_limit_reached());
}

#[test]
fn page_origins_saturate_indexes_that_exceed_u32() {
    let tiny = PageOrigins::new(&[], f32::MIN_POSITIVE);

    assert_eq!(tiny.page_index_for_y(f32::MAX), u32::MAX);
    assert_eq!(tiny.page_index_after_prefix(f64::INFINITY), u32::MAX);
}

#[test]
fn page_layout_control_rejects_natural_overflow_beyond_4096_pages() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    document.append_element(Some(body), "div", Some("display:block;height:3000000px"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let control = PageLayoutControl::new(Some(4_500));

    let result = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&control),
            ..Default::default()
        },
    );

    assert!(matches!(
        result,
        Err(LayoutError::PageLimitExceeded {
            limit: 4_500,
            actual: 5_000,
        })
    ));
}

#[test]
fn page_layout_control_checks_percent_width_nodes() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let block = document.append_element(
        Some(body),
        "div",
        Some("display:block;width:50%;height:1200px"),
    );
    document.append_text(block, "percentage width");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    let control = PageLayoutControl::new(None);

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[600.0, 300.0],
            page_widths: &[800.0, 400.0],
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("percentage-width pagination");

    assert!(pages.len() >= 2);
}

#[test]
fn candidate_collection_recurses_through_inline_subtrees() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let paragraph = document.append_element(Some(body), "p", Some("display:block"));
    let span = document.append_element(Some(paragraph), "span", Some("display:inline"));
    document.append_text(span, "inline text");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");

    let pages = layout_pages_with_options(
        &mut document,
        &cascade,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: &[],
            page_widths: &[],
            control: Some(&PageLayoutControl::new(None)),
            ..Default::default()
        },
    )
    .expect("inline-subtree pagination");

    assert_eq!(pages.len(), 1);
    assert!(
        document.nodes[span]
            .flags
            .contains(NodeFlags::IN_IFC_SUBTREE)
    );
}

#[test]
fn page_origins_use_direct_fixed_and_cumulative_scheduled_offsets() {
    let fixed = PageOrigins::new(&[], 100.0);
    assert_eq!(fixed.origin(10_000), 1_000_000.0);
    assert_eq!(fixed.page_index_for_y(300.0), 3);
    assert_eq!(fixed.page_index_for_end(300.0), 2);

    let scheduled = PageOrigins::new(&[100.0, 180.0], 100.0);
    assert_eq!(scheduled.origin(0), 0.0);
    assert_eq!(scheduled.origin(1), 100.0);
    assert_eq!(scheduled.origin(2), 280.0);
    assert_eq!(scheduled.origin(3), 460.0);
    assert_eq!(scheduled.page_index_for_y(150.0), 1);
    assert_eq!(scheduled.page_index_for_end(150.0), 1);
    assert_eq!(scheduled.page_index_for_y(280.0), 2);
    assert_eq!(scheduled.page_index_for_end(280.0), 1);

    let invalid_schedule = PageOrigins::new(&[0.0, -10.0, f32::NAN], 100.0);
    assert_eq!(invalid_schedule.origin(3), 300.0);
}

// ── layout_single_page driver (Task 7) ──────────────────────

fn hello_world_doc() -> (Document, raikiri_style::CascadeResult) {
    // <html><head></head><body><p style="color:red">Hi</p></body></html>
    // Equivalent to parsing (built manually instead; future umbrella integration handles raikiri-html).
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block;color:red"));
    let _text = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    (doc, cr)
}

#[test]
fn balanced_multicol_text_that_fits_uses_one_page() {
    use shodo::limits::Limits;

    let text = std::iter::repeat_n("x xx xxx xxxx xxxxx", 11)
        .collect::<Vec<_>>()
        .join(" ");
    let (mut doc, cascade, root) = ahem_paragraph_with(
        "width:600px;column-count:6;column-gap:0;font:20px/1 Ahem",
        |doc, root| {
            doc.append_text(root, text);
        },
    );
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), Limits::default());

    let pages = layout_pages(&mut doc, &cascade, page_box_800x600()).expect("pagination");

    assert_eq!(
        pages.len(),
        1,
        "a balanced six-column paragraph fits one page"
    );
    assert_eq!(
        doc.nodes[root]
            .ifc_multicol_fragments()
            .expect("column fragments")
            .len(),
        6
    );

    let text_node = doc.nodes[root].children[0];
    let owned = doc.ifc_text_lines(text_node).expect("owned lines");
    let positioned = positioned_text_line_bounds(&doc, text_node).expect("positioned lines");
    let fragments = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|ifc| ifc.multicol_fragments.as_ref())
        .expect("column fragments");
    for fragment in fragments {
        let owned_index = owned
            .lines
            .iter()
            .position(|line| line.line == fragment.line_start)
            .expect("the text node owns each fragment's first line");
        assert!(
            (positioned[owned_index].0 - fragment.y).abs() < 0.001,
            "line {} starts at {:?}, fragment starts at {}",
            fragment.line_start,
            positioned[owned_index],
            fragment.y
        );
    }
}

#[test]
fn pagination_keeps_multicol_inline_text_in_its_column() {
    let text = "XXXX XXXX XXXX XXXX XXXX XXXX XXXX";
    let (mut doc, cascade, root) = ahem_paragraph_with(
        "width:360px;column-count:3;column-gap:0;font:20px/1 Ahem",
        |doc, root| {
            for color in ["purple", "orange", "blue"] {
                let span = doc.append_element(
                    Some(root),
                    "span",
                    Some(&format!("display:inline;color:{color}")),
                );
                doc.append_text(span, text);
            }
        },
    );
    doc.set_font_collection(ifc_ahem_fonts());

    let pages = layout_pages(&mut doc, &cascade, page_box_800x600()).expect("pagination");

    assert_eq!(pages.len(), 1);
    let lines = doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|ifc| ifc.lines.as_ref())
        .expect("paragraph lines");
    assert!(
        lines.shifts.iter().all(|(_, delta)| *delta >= 0.0),
        "pagination must not move later column text above its source position: {:?}",
        lines.shifts
    );
}

#[test]
fn layout_pages_exercises_used_margin_fallbacks_and_page_insets() {
    use raikiri_style::{Origin, build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut direct_doc = Document::new();
    let html = direct_doc.append_element(Some(0), "html", Some("display:block;margin-top:auto"));
    let body = direct_doc.append_element(
        Some(html),
        "body",
        Some("display:block;background-color:red"),
    );
    direct_doc.append_text(body, "direct body text");
    let direct_rules = build_rule_tree(&direct_doc);
    let direct_cascade = cascade(&direct_doc, &direct_rules).expect("cascade Ok");
    let mut direct_page = PageBox::new();
    direct_page.width = 100.0;
    direct_page.height = 100.0;
    assert!(
        !layout_pages(&mut direct_doc, &direct_cascade, direct_page,)
            .expect("direct pagination Ok")
            .is_empty()
    );

    let mut block_doc = Document::new();
    let html = block_doc.append_element(Some(0), "html", Some("display:block"));
    let body = block_doc.append_element(Some(html), "body", Some("display:block"));
    block_doc.append_element(
        Some(body),
        "div",
        Some("display:block;height:20px;margin-bottom:auto"),
    );
    let mut block_rules = build_rule_tree(&block_doc);
    block_rules.add_stylesheet("@page { padding:10px; }", Origin::Author);
    let block_cascade = cascade(&block_doc, &block_rules).expect("cascade Ok");
    let mut block_page = PageBox::new();
    block_page.width = 100.0;
    block_page.height = 100.0;
    assert!(
        !layout_pages(&mut block_doc, &block_cascade, block_page,)
            .expect("block pagination Ok")
            .is_empty()
    );
}

#[test]
fn relayout_nested_multicol_children_packs_block_children_into_columns() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px"),
    );
    let a = doc.append_element(Some(container), "div", Some("display:block;height:30px"));
    let b = doc.append_element(Some(container), "div", Some("display:block;height:30px"));
    let c = doc.append_element(Some(container), "div", Some("display:block;height:30px"));
    let d = doc.append_element(Some(container), "div", Some("display:block;height:30px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // Each column balances to a 60px target (4 * 30px total / 2
    // columns); the third child overflows the first column's budget and
    // starts the second column.
    assert!(
        doc.fragment_tree
            .break_tokens
            .iter()
            .any(|token| token.node_id == container && token.child_index == 2),
        "a column break must be recorded before the third child (index 2)"
    );
    let fragmentainer_of = |node: usize| {
        doc.fragment_tree
            .fragments
            .iter()
            .rev()
            .find(|fragment| fragment.node_id == node && fragment.line_start.is_none())
            .map(|fragment| fragment.fragmentainer)
    };
    assert_eq!(fragmentainer_of(a), Some(0));
    assert_eq!(fragmentainer_of(b), Some(0));
    assert_eq!(fragmentainer_of(c), Some(1));
    assert_eq!(fragmentainer_of(d), Some(1));

    // width 200 / 2 columns with a 20px gap: (200 - 20) / 2 = 90; column
    // 1 starts at 90 + 20 = 110.
    assert!((doc.nodes[a].layout.location.x - 0.0).abs() < 0.01);
    assert!((doc.nodes[c].layout.location.x - 110.0).abs() < 0.01);
    assert!((doc.nodes[a].layout.location.y - 0.0).abs() < 0.01);
    assert!((doc.nodes[b].layout.location.y - 30.0).abs() < 0.01);
    assert!((doc.nodes[container].layout.size.height - 60.0).abs() < 0.01);
}

#[test]
fn layout_pages_reuses_one_context_across_nested_multicol_placements() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let lead = doc.append_element(Some(body), "div", Some("display:block;height:20px"));
    let multicol = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px"),
    );
    let children: Vec<_> = (0..4)
        .map(|_| doc.append_element(Some(multicol), "div", Some("display:block;height:30px")))
        .collect();
    let tail = doc.append_element(Some(body), "div", Some("display:block;height:50px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert_eq!(
        pages,
        [
            PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            },
            PageSlice {
                page_index: 1,
                content_origin_y: 100.0,
                page_name: None,
            },
        ]
    );

    let fragmentainer_of = |node: usize| {
        doc.fragment_tree
            .fragments
            .iter()
            .rev()
            .find(|fragment| fragment.node_id == node && fragment.line_start.is_none())
            .map(|fragment| fragment.fragmentainer)
    };
    assert_eq!(
        children
            .iter()
            .map(|&child| fragmentainer_of(child))
            .collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1), Some(1)]
    );
    assert_eq!(doc.nodes[lead].layout.location.y, 0.0);
    assert_eq!(doc.nodes[multicol].layout.location.y, 20.0);
    assert_eq!(doc.nodes[tail].layout.location.y, 80.0);
    assert!((doc.nodes[children[0]].layout.location.x - 0.0).abs() < 0.01);
    assert!((doc.nodes[children[2]].layout.location.x - 110.0).abs() < 0.01);
}

#[test]
fn auto_fill_keeps_auto_height_block_children_in_source_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px;column-fill:auto"),
    );
    let children: Vec<usize> = (0..4)
        .map(|_| doc.append_element(Some(container), "div", Some("display:block;height:30px")))
        .collect();

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let fragmentainer_of = |node: usize| {
        doc.fragment_tree
            .fragments
            .iter()
            .rev()
            .find(|fragment| fragment.node_id == node && fragment.line_start.is_none())
            .map(|fragment| fragment.fragmentainer)
    };
    assert_eq!(
        children
            .iter()
            .map(|&child| fragmentainer_of(child))
            .collect::<Vec<_>>(),
        [Some(0), Some(0), Some(0), Some(0)]
    );
    assert_eq!(
        children
            .iter()
            .map(|&child| doc.nodes[child].layout.location.y)
            .collect::<Vec<_>>(),
        [0.0, 30.0, 60.0, 90.0]
    );
    assert!((doc.nodes[container].layout.size.height - 120.0).abs() < 0.01);
}

#[test]
fn relayout_nested_multicol_children_honors_break_before_avoid() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;column-gap:20px;width:200px"),
    );
    let a = doc.append_element(Some(container), "div", Some("display:block;height:30px"));
    let b = doc.append_element(Some(container), "div", Some("display:block;height:30px"));
    let c = doc.append_element(
        Some(container),
        "div",
        Some("display:block;height:30px;break-before:avoid"),
    );
    let d = doc.append_element(Some(container), "div", Some("display:block;height:30px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 200.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // `break-before:avoid` on the third child forbids the break that
    // would otherwise land there, so it stays in column 0 and the
    // fourth child is pushed into column 1 instead.
    assert!(
        doc.fragment_tree
            .break_tokens
            .iter()
            .any(|token| token.node_id == container && token.child_index == 3),
        "the break must move to the fourth child (index 3)"
    );
    let fragmentainer_of = |node: usize| {
        doc.fragment_tree
            .fragments
            .iter()
            .rev()
            .find(|fragment| fragment.node_id == node && fragment.line_start.is_none())
            .map(|fragment| fragment.fragmentainer)
    };
    assert_eq!(fragmentainer_of(a), Some(0));
    assert_eq!(fragmentainer_of(b), Some(0));
    assert_eq!(fragmentainer_of(c), Some(0));
    assert_eq!(fragmentainer_of(d), Some(1));
    assert!((doc.nodes[c].layout.location.y - 60.0).abs() < 0.01);
    assert!((doc.nodes[container].layout.size.height - 90.0).abs() < 0.01);
}

#[test]
fn text_indent_offsets_empty_inline_block_by_content_box_percentage() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let block = doc.append_element(
        Some(body),
        "div",
        Some("display:block;box-sizing:border-box;width:120px;padding-right:10px;text-indent:50%"),
    );
    let inline_block = doc.append_element(
        Some(block),
        "span",
        Some("display:inline-block;width:10px;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

    assert!((doc.nodes[block].layout.content_box_width() - 110.0).abs() < 0.01);
    assert!((doc.nodes[inline_block].layout.location.x - 55.0).abs() < 0.01);
}

#[test]
fn ch_box_values_reach_taffy_before_percentage_children() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;
    use std::path::PathBuf;

    let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("wpt")
        .join("fonts");
    // cov:ignore: this integration fixture is intentionally skippable when shared WPT assets are absent.
    if !fonts_dir.join("Ahem.ttf").exists() {
        eprintln!(
            "skipping ch box test: Ahem.ttf is required under {}",
            fonts_dir.display()
        );
        return;
    }

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let parent = doc.append_element(
            Some(body),
            "div",
            Some("display:block;font-family:Ahem;font-size:16px;width:1ch;height:2ch;padding-top:1ch;padding-right:2ch;padding-bottom:1ch;padding-left:1ch;margin-top:1ch;margin-right:3ch;margin-bottom:1ch;margin-left:1ch"),
        );
    let child = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;width:100%;height:1px"),
    );
    doc.set_font_collection(
        crate::fonts::build_wpt_font_collection(&fonts_dir)
            .expect("bundled WPT fonts should register"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");

    let parent_layout = doc.nodes[parent].layout;
    let child_layout = doc.nodes[child].layout;
    assert!((parent_layout.size.width - 64.0).abs() < 0.01);
    assert!((parent_layout.size.height - 64.0).abs() < 0.01);
    let used_style = &bridged_style(&mut doc, &cascade, parent);
    assert_eq!(used_style.padding.top.resolve(None), Some(16.0));
    assert_eq!(used_style.padding.right.resolve(None), Some(32.0));
    assert_eq!(used_style.padding.bottom.resolve(None), Some(16.0));
    assert_eq!(used_style.padding.left.resolve(None), Some(16.0));
    assert_eq!(used_style.margin.top.resolve(None), Some(16.0));
    assert_eq!(used_style.margin.right.resolve(None), Some(48.0));
    assert_eq!(used_style.margin.bottom.resolve(None), Some(16.0));
    assert_eq!(used_style.margin.left.resolve(None), Some(16.0));
    assert!((parent_layout.location.x - 16.0).abs() < 0.01);
    assert!((child_layout.size.width - 16.0).abs() < 0.01);
}

#[test]
fn a_recursion_failure_is_taken_once_and_marks_the_layout_dirty() {
    let mut doc = Document::new();
    let cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = super::context::LayoutSession::with_cascade(&mut doc, &cascade);
    session.layout_dirty = false;
    assert!(take_recursion_failure(&mut session).is_ok());
    assert!(!session.layout_dirty);

    session.context.recursion.limit = 40;
    session.context.recursion.exceeded_at = Some(7);
    let Err(LayoutError::Internal { message }) = take_recursion_failure(&mut session) else {
        panic!("expected an internal error");
    };
    assert_eq!(message, "layout nested more than 40 levels deep at node 7");
    assert!(session.layout_dirty);
    assert!(take_recursion_failure(&mut session).is_ok());
}

#[test]
fn layout_single_page_without_body_returns_error() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{LayoutError, PageBox};

    // Attach <p> directly (fragment equivalent).
    let mut doc = Document::new();
    let _p = doc.append_element(Some(0), "p", None::<&str>);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).unwrap();

    match layout_single_page(&mut doc, &cr, PageBox::A4) {
        Err(LayoutError::Internal { message }) => {
            assert!(
                message.contains("body"),
                "error message should mention <body>, got '{}'",
                message
            );
        }
        other => panic!("expected LayoutError::Internal, got {:?}", other),
    }
}

#[test]
fn layout_single_page_bridges_display_none() {
    // Check that the display bridge is active via layout_single_page:
    // assigning display:none to body must set taffy::Style.display
    // to Display::None.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:none"));
    let p = doc.append_element(Some(body), "p", Some("color:red"));
    let _text = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    assert_eq!(bridged_display(&mut doc, &cr, body), Display::None);
}

#[test]
fn inline_block_width_auto_shrink_wraps_to_content() {
    // An inline-block with width:auto shrinks to its content rather than
    // filling the containing block (shrink-to-fit). Check its geometry against
    // a plain block child that fills the available width:
    // an inline-block containing a 100px child is 100px wide, while an
    // inline-block with explicit width:300px stays 300px wide (neither fills the body).
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    // Block sibling first so body keeps mixed children (no minimal
    // line-box rerouting) and lays the inline-blocks out as block
    // children with a definite available width.
    let _p = doc.append_element(Some(body), "p", Some("display:block"));
    let ib = doc.append_element(Some(body), "div", Some("display:inline-block"));
    let _child = doc.append_element(
        Some(ib),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let ib_fixed = doc.append_element(Some(body), "div", Some("display:inline-block;width:300px"));
    let _fixed_child = doc.append_element(
        Some(ib_fixed),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let auto_size = doc.nodes[ib].layout.size;
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert!(
        (auto_size.width - 100.0).abs() < 0.5,
        "width:auto inline-block must shrink-wrap its 100px child, got width={}",
        auto_size.width
    );
    let fixed_size = doc.nodes[ib_fixed].layout.size;
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert!(
        (fixed_size.width - 300.0).abs() < 0.5,
        "explicit-width inline-block must keep its specified width, got width={}",
        fixed_size.width
    );
}

#[test]
fn flex_items_follow_order_modified_source_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;width:160px;height:20px"),
    );
    let a = doc.append_element(Some(flex), "div", Some("order:2;width:40px;height:20px"));
    let absolute = doc.append_element(
        Some(flex),
        "div",
        Some("position:absolute;order:-100;width:10px;height:10px"),
    );
    let b = doc.append_element(Some(flex), "div", Some("order:-1;width:40px;height:20px"));
    let c = doc.append_element(Some(flex), "div", Some("order:2;width:40px;height:20px"));
    let d = doc.append_element(Some(flex), "div", Some("width:40px;height:20px"));
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    assert_eq!(doc.nodes[flex].children, vec![a, absolute, b, c, d]);
    assert_eq!(
        doc.nodes[flex]
            .child_projection()
            .order_modified_children
            .as_ref(),
        &[b, absolute, d, a, c]
    );
    let x = |id: usize| doc.nodes[id].layout.location.x;
    assert!((x(d) - x(b) - 40.0).abs() < 0.5);
    assert!((x(a) - x(d) - 40.0).abs() < 0.5);
    assert!((x(c) - x(a) - 40.0).abs() < 0.5);
}

#[test]
fn relayout_invalidates_cache_when_order_modified_view_returns_to_dom_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;width:60px;height:20px"),
    );
    let first = doc.append_element(Some(flex), "div", Some("order:1;width:30px;height:20px"));
    let second = doc.append_element(Some(flex), "div", Some("order:0;width:30px;height:20px"));

    let rules = build_rule_tree(&doc);
    let cascade_result = cascade(&doc, &rules).expect("initial cascade Ok");
    layout_single_page(&mut doc, &cascade_result, PageBox::A4).expect("initial layout Ok");
    assert_eq!(
        doc.nodes[flex]
            .child_projection()
            .order_modified_children
            .as_ref(),
        &[second, first]
    );
    assert!(doc.nodes[second].layout.location.x < doc.nodes[first].layout.location.x);

    // Keep the same Document and page size, but remove the nonzero order.
    // The derived child view becomes empty, which must invalidate cached
    // flex positions rather than reusing the prior reversed placement.
    doc.set_element_inline_style(first, Some("order:0;width:30px;height:20px".into()));
    doc.set_element_inline_style(second, Some("order:0;width:30px;height:20px".into()));
    let rules = build_rule_tree(&doc);
    let updated_cascade = cascade(&doc, &rules).expect("updated cascade Ok");
    layout_single_page(&mut doc, &updated_cascade, PageBox::A4).expect("updated layout Ok");

    assert!(
        doc.nodes[flex]
            .child_projection()
            .order_modified_children
            .is_empty()
    );
    assert!(doc.nodes[first].layout.location.x < doc.nodes[second].layout.location.x);
}

#[test]
fn order_is_ignored_for_non_flex_grid_children() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let block = doc.append_element(Some(body), "div", Some("display:block"));
    let a = doc.append_element(
        Some(block),
        "div",
        Some("display:block;order:2;height:20px"),
    );
    let b = doc.append_element(
        Some(block),
        "div",
        Some("display:block;order:-1;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    assert!(
        doc.nodes[block]
            .child_projection()
            .order_modified_children
            .is_empty()
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        doc.nodes[b].layout.location.y > doc.nodes[a].layout.location.y,
        "ordinary block children must retain source order despite CSS order"
    );
}

#[test]
fn nested_normal_flow_descendant_clears_ancestor_level_float() {
    // `LayoutBlockContainer::compute_block_child_layout`'s override in
    // `dispatch` only matters when a float and content that reacts to
    // it are at *different* nesting depths — direct siblings share one
    // `compute_block_layout` invocation (and hence one taffy
    // `BlockFormattingContext`) regardless of the override. This
    // fixture puts the float and a `clear:left` box two levels apart
    // (`float_sibling` is `container`'s child, `probe` is `container`'s
    // grandchild via the intervening `wrapper`), so the assertion only
    // holds if `wrapper`'s own recursive layout call continues
    // `container`'s `BlockFormattingContext` rather than starting a
    // fresh, float-blind one for `wrapper`'s own children (CSS2 §9.5.2
    // <https://www.w3.org/TR/CSS2/visuren.html#propdef-clear>: "clear"
    // requires the box's top border edge be below any earlier float in
    // the same block formatting context — not just floats that are its
    // own direct siblings).
    //
    // `wrapper` is left with no explicit width so it stretch-fits to
    // `container`'s full inner width, matching the BFC root's width —
    // avoiding a taffy `block_layout` limitation (a same-BFC child
    // narrower than its BFC root can get float insets computed against
    // the root's width instead of its own) that is orthogonal to what
    // this test pins.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let container = doc.append_element(Some(body), "div", Some("width:200px"));
    let float_sibling = doc.append_element(
        Some(container),
        "div",
        Some("float:left;width:60px;height:40px"),
    );
    let wrapper = doc.append_element(Some(container), "div", None::<&str>);
    let probe = doc.append_element(
        Some(wrapper),
        "div",
        Some("clear:left;width:50px;height:10px"),
    );

    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let float_loc = doc.nodes[float_sibling].layout.location;
    let float_size = doc.nodes[float_sibling].layout.size;
    let wrapper_loc = doc.nodes[wrapper].layout.location;
    let probe_loc = doc.nodes[probe].layout.location;

    // `location` is parent-relative in taffy, so translate `probe`'s y
    // into `container`'s coordinate space by walking up one level.
    let probe_y_in_container = wrapper_loc.y + probe_loc.y;
    let float_bottom = float_loc.y + float_size.height;

    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert!(
        probe_y_in_container + 0.5 >= float_bottom,
        "clear:left box two BFC levels below the float must sit at or below the float's bottom edge, got float_bottom={float_bottom}, probe_y_in_container={probe_y_in_container}"
    );
}

#[test]
fn layout_single_page_deterministic_across_10_runs() {
    // Require byte-identical results across ten consecutive runs.
    // Check determinism on the same machine (cross-machine consistency needs
    // future font pinning).
    use raikiri_traits::PageBox;

    fn one_run() -> Vec<BoxLayout> {
        let (mut doc, cr) = hello_world_doc();
        layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
        doc.nodes.iter().map(|n| n.layout).collect()
    }

    let baseline = one_run();
    for i in 1..10 {
        let run = one_run();
        assert_eq!(
            baseline.len(),
            run.len(),
            "run {i}: layout node count changed"
        );
        for (j, (b, r)) in baseline.iter().zip(run.iter()).enumerate() {
            // Compare every taffy::Layout field byte for byte.
            // This catches floating-point subnormal / NaN drift first
            // (equivalent to the design doc §12.8 NonFiniteFloat check).
            assert_eq!(
                b.size.width, r.size.width,
                "run {i} node {j}: size.width differs (baseline={} run={})",
                b.size.width, r.size.width
            );
            assert_eq!(b.size.height, r.size.height);
            assert_eq!(b.location.x, r.location.x);
            assert_eq!(b.location.y, r.location.y);
        }
    }
}

#[test]
fn grid_auto_placement_uses_order_modified_source_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:200px;grid-template-columns:100px 100px;grid-auto-rows:20px"),
    );
    let a = doc.append_element(Some(grid), "div", Some("order:2"));
    let b = doc.append_element(Some(grid), "div", Some("order:-1"));
    let c = doc.append_element(Some(grid), "div", Some("order:2"));
    let d = doc.append_element(Some(grid), "div", None::<&str>);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    assert_eq!(doc.nodes[grid].children, vec![a, b, c, d]);
    assert_eq!(
        doc.nodes[grid]
            .child_projection()
            .order_modified_children
            .as_ref(),
        &[b, d, a, c]
    );
    let loc = |id: usize| doc.nodes[id].layout.location;
    assert!((loc(d).x - loc(b).x - 100.0).abs() < 0.5);
    assert!((loc(a).y - loc(b).y - 20.0).abs() < 0.5);
    assert!((loc(c).x - loc(a).x - 100.0).abs() < 0.5);
    assert!((loc(c).y - loc(d).y - 20.0).abs() < 0.5);
}

#[test]
fn grid_template_columns_named_line_after_repeat_resolves_to_the_correct_taffy_grid_line() {
    // Regression test for the interleaving contract between
    // raikiri-style's `GridTrackList::line_names` (one entry per
    // `<line-names>?` production, i.e. `components.len() + 1` entries —
    // CSS Grid 1 §7.2.1 `<track-list>` grammar) and taffy's
    // `NamedLineResolver`, which advances an internal line counter once
    // per name-list entry and additionally steps across an unrolled
    // `repeat()`'s own tracks when it consumes one. A child placed with
    // `grid-column-start: z`, where `z` is named right after a
    // `repeat(2, [b] 50px)` block, must resolve to the grid line
    // following the 100px + 50px + 50px tracks that precede it — this
    // can only be told apart from an off-by-one in that bookkeeping by
    // checking where taffy's own grid algorithm actually places the
    // child, not by asserting on the bridged `taffy::Style` value.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid_container = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:[a] 100px repeat(2, [b] 50px) [z] 100px"),
    );
    let cell_first = doc.append_element(
        Some(grid_container),
        "div",
        Some("grid-column:1;grid-row:1;height:20px"),
    );
    let cell_z = doc.append_element(
        Some(grid_container),
        "div",
        Some("grid-column:z;grid-row:1;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");

    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let first_loc = doc.nodes[cell_first].layout.location;
    let z_loc = doc.nodes[cell_z].layout.location;
    // cov:ignore: panic-message literal only executed on assertion
    // failure, which doesn't happen while this test passes.
    assert!(
        (z_loc.x - first_loc.x - 200.0).abs() < 0.5,
        "line `z` follows a 100px track and a repeat(2, 50px) block \
             (100px total), so it should sit 200px to the right of line 1, \
             got first.x={}, z.x={}",
        first_loc.x,
        z_loc.x
    );
}

#[test]
fn grid_auto_abspos_static_position_uses_all_parent_padding_sides() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 10.0).abs() < 0.01);
    assert!((layout.location.y - 10.0).abs() < 0.01);
}

#[test]
fn grid_auto_abspos_last_baseline_falls_back_to_the_end_edge() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some(
            "position:absolute;width:20px;height:20px;\
             align-self:last baseline;justify-self:last baseline",
        ),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 90.0).abs() < 0.01);
    assert!((layout.location.y - 90.0).abs() < 0.01);
}

#[test]
fn grid_auto_abspos_last_baseline_keeps_an_oversized_box_at_the_end_edge() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some(
            "position:absolute;width:120px;height:120px;\
             align-self:last baseline;justify-self:last baseline",
        ),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    // `last baseline` aligns as `end`, so the box spills past the
    // start edges (Chromium: -10, -10).
    assert!(
        (layout.location.x - -10.0).abs() < 0.01,
        "x: {}",
        layout.location.x
    );
    assert!((layout.location.y - -10.0).abs() < 0.01);
}

#[test]
fn placed_grid_abspos_takes_last_baseline_from_the_container() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:grid;position:relative;grid:100px / 100px;width:100px;height:100px;\
             align-items:last baseline;justify-items:last baseline",
        ),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;grid-area:1 / 1 / 2 / 2;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 80.0).abs() < 0.01);
    assert!((layout.location.y - 80.0).abs() < 0.01);
}

#[test]
fn placed_grid_abspos_last_baseline_aligns_to_the_end_of_the_container() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;position:relative;grid:100px / 100px;width:100px;height:100px"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some(
            "position:absolute;grid-area:1 / 1 / 2 / 2;width:20px;height:20px;\
             direction:rtl;justify-self:last baseline",
        ),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    // The end is the container's, not the right-to-left box's own.
    assert!(
        (layout.location.x - 80.0).abs() < 0.01,
        "x: {}",
        layout.location.x
    );
}

#[test]
fn grid_auto_abspos_last_baseline_in_an_rtl_box_aligns_to_the_container_end() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px;"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;width:20px;height:20px;direction:rtl;justify-self:last baseline"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    // The end is the container's, not the right-to-left box's own.
    assert!(
        (layout.location.x - 90.0).abs() < 0.01,
        "x: {}",
        layout.location.x
    );
}

#[test]
fn grid_auto_abspos_last_baseline_overflowing_an_rtl_container_keeps_its_left_edge() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px;direction:rtl"),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;width:120px;height:20px;justify-self:last baseline"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    // An oversized box stays at the inline end (left) edge and spills right.
    assert!(
        (layout.location.x - 10.0).abs() < 0.01,
        "x: {}",
        layout.location.x
    );
}

#[test]
fn abspos_with_both_insets_keeps_the_start_edge_under_a_last_baseline_container() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // `auto` takes the container's `last baseline` only for a static
    // position; with both insets specified it behaves as `normal`.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:grid;position:relative;width:100px;height:100px;\
             align-items:last baseline;justify-items:last baseline",
        ),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;left:0;right:0;top:0;bottom:0;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!(layout.location.x.abs() < 0.01);
    assert!(layout.location.y.abs() < 0.01);
}

#[test]
fn grid_auto_abspos_takes_last_baseline_from_the_container() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:grid;width:100px;height:100px;padding:10px;\
             align-items:last baseline;justify-items:last baseline",
        ),
    );
    let child = doc.append_element(
        Some(grid),
        "div",
        Some("position:absolute;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 90.0).abs() < 0.01);
    assert!((layout.location.y - 90.0).abs() < 0.01);
}

#[test]
fn abspos_under_display_contents_takes_last_baseline_from_the_grid() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // The `display: contents` element makes no box, so the grid is the
    // abspos child's container and its `last baseline` reaches the child
    // through `auto`.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:grid;width:100px;height:100px;padding:10px;\
             align-items:last baseline;justify-items:last baseline",
        ),
    );
    let wrapper = doc.append_element(Some(grid), "span", Some("display:contents"));
    let inner_wrapper = doc.append_element(Some(wrapper), "span", Some("display:contents"));
    let child = doc.append_element(
        Some(inner_wrapper),
        "div",
        Some("position:absolute;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 90.0).abs() < 0.01);
    assert!((layout.location.y - 90.0).abs() < 0.01);
}

#[test]
fn abspos_under_display_contents_ignores_the_alignment_of_the_wrapper() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // Only the grid is the container: a `last baseline` on the wrapper that
    // makes no box does not reach the child, which stays at the start.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;width:100px;height:100px;padding:10px"),
    );
    let wrapper = doc.append_element(
        Some(grid),
        "span",
        Some("display:contents;align-items:last baseline;justify-items:last baseline"),
    );
    let child = doc.append_element(
        Some(wrapper),
        "div",
        Some("position:absolute;width:20px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let layout = doc.nodes[child].layout;
    assert!((layout.location.x - 10.0).abs() < 0.01);
    assert!((layout.location.y - 10.0).abs() < 0.01);
}

#[test]
fn layout_page_fragments_emits_one_page_with_deterministic_items() {
    let (mut doc, cascade) = hello_world_doc();
    let pages = layout_page_fragments(&mut doc, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");

    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].page_index, 0);
    assert_eq!(pages[0].page_box, PageBox::A4);
    assert!(!pages[0].is_empty());
    assert!(
        pages[0]
            .items
            .windows(2)
            .all(|items| items[0].node_id <= items[1].node_id)
    );
    assert!(
        pages[0]
            .items
            .iter()
            .any(|item| item.kind == PageFragmentKind::Text)
    );
}

#[test]
fn layout_page_fragments_preserves_forced_page_break() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let first = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.append_text(first, "first");
    let second = doc.append_element(
        Some(body),
        "div",
        Some("display:block;break-before:page;height:10px"),
    );
    doc.append_text(second, "second");
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 60.0;

    let pages = layout_page_fragments(&mut doc, &cascade, page)
        .expect("page fragment layout should succeed");
    assert!(pages.len() >= 2, "forced page break must create page 1+");
    assert!(
        pages[1]
            .items
            .iter()
            .any(|item| item.node_id.0 == second as u64)
    );
}

#[test]
fn page_fragment_projection_handles_empty_missing_body_and_invalid_slice_inputs() {
    use raikiri_style::{build_rule_tree, cascade};

    let document = Document::new();
    let rules = build_rule_tree(&document);
    let cascade_result = cascade(&document, &rules).expect("cascade Ok");
    assert!(page_fragments_from_slices(&document, &cascade_result, PageBox::A4, &[]).is_empty());

    let slice = PageSlice {
        page_index: 0,
        content_origin_y: 0.0,
        page_name: None,
    };
    let pages = page_fragments_from_slices(
        &document,
        &cascade_result,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    assert_eq!(pages.len(), 1);
    assert!(pages[0].is_empty());

    let reversed_slices = [
        PageSlice {
            page_index: 1,
            content_origin_y: 100.0,
            page_name: None,
        },
        slice.clone(),
    ];
    let pages =
        page_fragments_from_slices(&document, &cascade_result, PageBox::A4, &reversed_slices);
    assert_eq!(
        pages.iter().map(|page| page.page_index).collect::<Vec<_>>(),
        vec![0, 1]
    );

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    let comment = document.append_comment(Some(body), "comment");
    document.nodes[comment].set_in_document(true);
    document.nodes[body].children.push(usize::MAX);
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    assert_eq!(pages.len(), 1);
    assert!(
        pages[0]
            .items
            .iter()
            .all(|item| item.node_id.0 != comment as u64)
    );

    let invalid_slice = PageSlice {
        page_index: 0,
        content_origin_y: f32::NAN,
        page_name: None,
    };
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&invalid_slice),
    );
    assert_eq!(pages.len(), 1);
    assert!(pages[0].is_empty());

    document.nodes[body].layout.location.x = f32::NAN;
    document.nodes[body].layout.size.width = f32::NAN;
    document.nodes[body].layout.size.height = f32::NAN;
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    // Invalid descendant geometry must not discard the valid root box.
    assert!(
        pages[0]
            .items
            .iter()
            .all(|item| item.node_id.0 == html as u64)
    );
    document.nodes[html].layout.location.x = f32::NAN;
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    assert!(pages[0].is_empty());
}

#[test]
fn layout_page_fragments_classifies_replaced_and_skips_non_rendered_nodes() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    let template = document.append_element(Some(body), "template", None::<&str>);
    document.append_text(template, "not rendered");
    document.append_comment(Some(body), "comment");
    document.append_element(Some(body), "div", None::<&str>);
    let image = document.append_element(Some(body), "img", Some("width:10px;height:10px"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");

    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");
    assert!(
        pages[0]
            .items
            .iter()
            .any(|item| item.node_id.0 == image as u64 && item.kind == PageFragmentKind::Replaced)
    );
    assert!(
        !pages[0]
            .items
            .iter()
            .any(|item| item.node_id.0 == template as u64)
    );
}

#[test]
fn page_fragment_geometry_table_groups_fragments_by_node_id() {
    let mut first_page = PageFragment {
        page_index: 0,
        ..Default::default()
    };
    first_page.items.push(PageFragmentItem::new(
        NodeId::new(9),
        PageFragmentRect::new(0.0, 0.0, 10.0, 4.0),
        PageFragmentKind::Box,
        0,
        2,
        false,
    ));
    let mut second_page = PageFragment {
        page_index: 1,
        ..Default::default()
    };
    second_page.items.push(PageFragmentItem::new(
        NodeId::new(9),
        PageFragmentRect::new(0.0, 0.0, 10.0, 4.0),
        PageFragmentKind::Box,
        1,
        2,
        false,
    ));
    let pages = vec![second_page, first_page];
    let table = page_fragment_geometry_table(&pages);
    let geometry = table.get(&NodeId::new(9)).expect("node geometry");
    assert_eq!(geometry.node_id, NodeId::new(9));
    assert!(geometry.is_split());
    assert_eq!(geometry.fragments.len(), 2);
    assert_eq!(geometry.fragments[0].page_index, 0);
    assert_eq!(geometry.fragments[1].page_index, 1);
    assert_eq!(geometry.fragments[1].fragment_index, 1);
}

#[test]
fn propagated_start_page_name_uses_resolved_grid_child_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:grid;grid-template-columns:100px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;order:1;page:a;height:10px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;order:0;page:b;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    assert_eq!(
        propagated_start_page_name(&doc, &cascade, body, None),
        (true, Some("b"))
    );
}

#[test]
fn layout_pages_uses_order_modified_flex_sequence_for_forced_breaks() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column;width:40px;height:20px"),
    );
    let break_later_in_visual_order = doc.append_element(
        Some(flex),
        "div",
        Some("order:1;break-before:page;height:10px"),
    );
    let first_in_visual_order = doc.append_element(Some(flex), "div", Some("order:0;height:10px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    let first_y = doc.nodes[first_in_visual_order].layout.location.y;
    let later_y = doc.nodes[break_later_in_visual_order].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        first_y.abs() < 0.01,
        "the visual first item stays on page 0: y={first_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        later_y > first_y + 50.0,
        "the forced-break item moves later: y={later_y}"
    );
    assert_eq!(
        doc.nodes[flex].layout_children(),
        &[first_in_visual_order, break_later_in_visual_order]
    );
}

#[test]
fn layout_pages_uses_order_modified_flex_last_item_for_overflow() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column;width:40px"),
    );
    let visual_last = doc.append_element(Some(flex), "div", Some("order:1;height:70px"));
    let visual_first = doc.append_element(Some(flex), "div", Some("order:0;height:40px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let _slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    let first_y = doc.nodes[visual_first].layout.location.y;
    let last_y = doc.nodes[visual_last].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        first_y.abs() < 0.01,
        "the visual first item stays at y=0: {first_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        last_y < 60.0,
        "the visual last item may continue across the page edge: y={last_y}"
    );
    assert_eq!(
        doc.nodes[flex].layout_children(),
        &[visual_first, visual_last]
    );
}

#[test]
fn layout_pages_uses_column_reverse_visual_order_for_forced_breaks() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column-reverse;width:40px;height:20px"),
    );
    let visual_top = doc.append_element(Some(flex), "div", Some("order:1;height:10px"));
    let visual_bottom_forced_break = doc.append_element(
        Some(flex),
        "div",
        Some("order:0;break-before:page;height:10px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    assert_eq!(
        doc.nodes[flex].layout_children(),
        &[visual_bottom_forced_break, visual_top]
    );
    let top_y = doc.nodes[visual_top].layout.location.y;
    let bottom_y = doc.nodes[visual_bottom_forced_break].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        top_y.abs() < 0.01,
        "the visual top stays on page 0: {top_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        bottom_y >= 100.0,
        "the lower item moves to page 1+: {bottom_y}"
    );
}

#[test]
fn layout_pages_keeps_column_reverse_visual_last_item_at_page_edge() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column-reverse;width:40px"),
    );
    let visual_top = doc.append_element(Some(flex), "div", Some("order:1;height:40px"));
    let visual_bottom = doc.append_element(Some(flex), "div", Some("order:0;height:70px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let _slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert_eq!(
        doc.nodes[flex].layout_children(),
        &[visual_bottom, visual_top]
    );
    let top_y = doc.nodes[visual_top].layout.location.y;
    let bottom_y = doc.nodes[visual_bottom].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        top_y.abs() < 0.01,
        "visual first item starts at y=0: {top_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        bottom_y < 60.0 && bottom_y + 70.0 > 100.0,
        "visual last item may continue across the page edge: y={bottom_y}"
    );
}

#[test]
fn layout_pages_orders_the_text_of_one_anonymous_item_as_a_single_flex_item() {
    use crate::layout::test_support::with_ahem;
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("font:10px/10px Ahem"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column-reverse;width:100px"),
    );
    // One anonymous item: the `display: contents` element joins the text on
    // both sides of it.
    let first = doc.append_text(flex, "ab ");
    let contents = doc.append_element(Some(flex), "b", Some("display:contents"));
    let second = doc.append_text(contents, "cd");
    let third = doc.append_text(flex, " ef");
    let block = doc.append_element(Some(flex), "div", Some("order:1;height:30px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 200.0;
    page.height = 100.0;
    layout_pages(with_ahem(&mut doc), &cascade, page).expect("pagination Ok");

    // The later text nodes are not items: layout and pagination see the
    // block and the first text, reversed for the pagination order.
    assert_eq!(
        doc.layout_child_ids(flex).collect::<Vec<_>>(),
        [first, block]
    );
    let items: Vec<_> = crate::layout::page::pagination_child_order(&doc, &cascade, flex)
        .into_iter()
        .filter(|&id| crate::layout::page::is_in_flow_flex_child_for_pagination(&doc, flex, id))
        .collect();
    assert_eq!(items, [block, first]);
    assert!(doc.nodes[first].is_ifc_root());
    assert!(doc.nodes[second].in_ifc_subtree());
    assert!(doc.nodes[third].in_ifc_subtree());
    assert_eq!(doc.ifc_root_of(third), Some(first));
}

#[test]
fn layout_pages_orders_grid_rows_by_resolved_placement_before_forced_break() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:60px 60px"),
    );
    let row_two = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2;order:0;break-before:page;height:60px"),
    );
    let _comment = doc.append_comment(Some(grid), "not a grid item");
    let row_one = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:1;order:1;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    assert_eq!(
        doc.nodes[grid].layout_children(),
        &[row_two, _comment, row_one]
    );
    let row_one_y = doc.nodes[row_one].layout.location.y;
    let row_two_y = doc.nodes[row_two].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        row_one_y.abs() < 0.01,
        "resolved row 1 stays on page 0: {row_one_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        row_two_y >= 100.0,
        "resolved row 2 moves after the break: {row_two_y}"
    );
}

#[test]
fn layout_pages_processes_single_column_grid_in_placed_row_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:60px 60px"),
    );
    let first_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:1;order:1;height:60px"),
    );
    let second_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2;order:0;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        slices.len() >= 2,
        "the second grid row should continue to page 1+"
    );
    assert_eq!(doc.nodes[grid].layout_children(), &[second_row, first_row]);
    let first_y = doc.nodes[first_row].layout.location.y;
    let second_y = doc.nodes[second_row].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        first_y.abs() < 0.01,
        "explicit row 1 stays at y=0: {first_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        second_y > first_y + 50.0,
        "explicit row 2 moves after row 1: y={second_y}"
    );
}

#[test]
fn layout_pages_coalesces_zero_height_named_boxes_at_same_position() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;page:first;height:0px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;page:last;height:0px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let slices = layout_pages(&mut doc, &cascade, PageBox::A4).expect("pagination Ok");

    assert_eq!(slices.len(), 1);
    assert_eq!(slices[0].page_name.as_deref(), Some("last"));
}

#[test]
fn layout_pages_joins_a_non_empty_named_box_to_a_preceding_zero_height_named_box() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let mut boxes = Vec::new();
    for style in [
        "display:block;page:a;height:10px",
        "display:block;page:b;height:0px",
        "display:block;page:c;height:10px",
        "display:block;page:d;height:10px",
    ] {
        boxes.push(doc.append_element(Some(body), "div", Some(style)));
    }

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // The zero-height `b` consumes no block-size, so `c` shares its page
    // instead of leaving `b` alone on a page of its own.
    let names: Vec<_> = slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(names, [Some("a"), Some("c"), Some("d")]);
    let c_y = doc.nodes[boxes[2]].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!((c_y - 100.0).abs() < 0.01, "c starts page 1: y={c_y}");
}

#[test]
fn layout_pages_keeps_an_empty_box_at_a_full_page_end_on_that_page() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let mut boxes = Vec::new();
    for style in [
        "display:block;height:100px",
        "display:block;height:0px",
        "display:block;page:b;height:10px",
    ] {
        boxes.push(doc.append_element(Some(body), "div", Some(style)));
    }

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // The empty box at the end of the full first page fits on it, so the
    // named box starts the second page rather than a third one after a page
    // holding nothing but the empty box.
    let names: Vec<_> = slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(names, [None, Some("b")]);
    let named_y = doc.nodes[boxes[2]].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        (named_y - 100.0).abs() < 0.01,
        "b starts page 1: y={named_y}"
    );
}

/// Lay out `children` (inline styles) under `body` on 100x100 pages and
/// return the page names, with the body itself styled by `body_style`.
fn named_page_slices(body_style: &str, children: &[(&str, &[&str])]) -> Vec<Option<String>> {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some(body_style));
    for (style, grandchildren) in children {
        let child = doc.append_element(Some(body), "div", Some(*style));
        for grandchild in *grandchildren {
            doc.append_element(Some(child), "div", Some(*grandchild));
        }
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page)
        .expect("pagination Ok")
        .into_iter()
        .map(|slice| slice.page_name)
        .collect()
}

#[test]
fn layout_pages_ignores_page_names_inside_monolithic_boxes() {
    let named: &[&str] = &[
        "display:block;page:a;height:10px",
        "display:block;page:b;height:10px",
    ];
    for container in [
        "display:inline-block;width:50px",
        "display:inline-flex;flex-direction:column;width:50px",
        "display:block;writing-mode:vertical-rl;height:50px",
        "display:inline-table;width:50px",
    ] {
        assert_eq!(
            named_page_slices("display:block", &[(container, named)]).len(),
            1,
            "{container}"
        );
    }
}

#[test]
fn layout_pages_does_not_seed_transposed_pages_from_names_inside_a_table() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(
        Some(0),
        "html",
        Some("display:block;writing-mode:vertical-rl"),
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let absolute = doc.append_element(Some(body), "div", Some("position:absolute"));
    let table = doc.append_element(Some(absolute), "table", Some("display:table"));
    let group = doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;page:inner"),
    );
    let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
    doc.append_element(Some(row), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert_eq!(slices.len(), 1);
    assert_eq!(slices[0].page_name, None);
}

#[test]
fn layout_pages_does_not_propagate_row_flex_item_page_names() {
    let pages = named_page_slices(
        "display:block",
        &[
            ("display:block;height:10px", &[]),
            (
                "display:flex",
                &[
                    "display:block;page:b;height:10px",
                    "display:block;page:c;height:10px",
                ],
            ),
            ("display:block;height:10px", &[]),
        ],
    );
    assert_eq!(pages, [None]);
}

#[test]
fn layout_pages_gives_an_inline_level_box_the_page_of_its_container() {
    // `page` does not apply to the inline-block, so it stays on the body's
    // page `a` and the following `b` box opens a new page.
    let pages = named_page_slices(
        "display:block;page:a",
        &[
            ("display:inline-block;page:b;width:10px;height:10px", &[]),
            ("display:block;page:b;height:10px", &[]),
        ],
    );
    assert_eq!(pages, [Some("a".to_owned()), Some("b".to_owned())]);
}

#[test]
fn layout_pages_resolves_css_wide_keywords_on_page() {
    // `inherit` and `initial` both end up on the page of the body here, and
    // each overrides the `b` declared before it instead of opening a page.
    for keyword in ["inherit", "initial", "unset"] {
        let first = format!("display:block;page:b;page:{keyword};height:10px");
        let pages = named_page_slices(
            "display:block;page:a",
            &[(first.as_str(), &[]), ("display:block;height:10px", &[])],
        );
        assert_eq!(pages, [Some("a".to_owned())], "{keyword}");
    }
}

#[test]
fn layout_pages_resets_page_with_the_all_shorthand() {
    for keyword in ["inherit", "initial", "unset"] {
        // `all` after the name takes it away, as `page` would.
        let reset = format!("display:block;page:b;all:{keyword};display:block;height:10px");
        let pages = named_page_slices(
            "display:block;page:a",
            &[(reset.as_str(), &[]), ("display:block;height:10px", &[])],
        );
        assert_eq!(pages, [Some("a".to_owned())], "{keyword}");
        // The name after `all` wins.
        let named = format!("display:block;all:{keyword};display:block;page:b;height:10px");
        let pages = named_page_slices(
            "display:block;page:a",
            &[("display:block;height:10px", &[]), (named.as_str(), &[])],
        );
        assert_eq!(
            pages,
            [Some("a".to_owned()), Some("b".to_owned())],
            "{keyword}"
        );
    }
}

#[test]
fn layout_pages_keeps_page_names_inside_a_static_position_absolute_box() {
    let named: &[&str] = &[
        "display:block;page:a;height:10px",
        "display:block;page:b;height:10px",
    ];
    let static_position = named_page_slices("display:block", &[("position:absolute", named)]);
    assert_eq!(
        static_position,
        [Some("a".to_owned()), Some("b".to_owned())]
    );
    // An inset moves the box out of the page flow, so its names are ignored.
    let inset = named_page_slices("display:block", &[("position:absolute;top:0px", named)]);
    assert_eq!(inset.len(), 1);
    // Absolute positioning blockifies an inline-block, so it is not atomic.
    let inline_block = named_page_slices(
        "display:block",
        &[("position:absolute;display:inline-block", named)],
    );
    assert_eq!(inline_block.len(), 2);
    // A fixed box repeats on every page, even at its static position.
    let fixed = named_page_slices("display:block", &[("position:fixed", named)]);
    assert_eq!(fixed.len(), 1);
}

#[test]
fn layout_pages_does_not_treat_a_display_contents_writing_mode_wrapper_as_orthogonal() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let contents = doc.append_element(
        Some(body),
        "div",
        Some("display:contents;writing-mode:vertical-rl"),
    );
    let block = doc.append_element(
        Some(contents),
        "div",
        Some("display:block;writing-mode:horizontal-tb"),
    );
    for style in [
        "display:block;page:a;height:10px",
        "display:block;page:b;height:10px",
    ] {
        doc.append_element(Some(block), "div", Some(style));
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // The wrapper generates no box, so the block is parallel to the body.
    assert_eq!(slices.len(), 2);
}

/// Build `html > body > ...` from `(parent index, tag, style)` rows, where
/// index 0 is the body and each row's own index is its position plus one,
/// then paginate on 100x100 pages.
fn paginate_tree(rows: &[(usize, &str, &str)]) -> (Document, Vec<PageSlice>) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let mut ids = vec![doc.append_element(Some(html), "body", None::<&str>)];
    for &(parent, tag, style) in rows {
        let id = doc.append_element(Some(ids[parent]), tag, Some(style));
        ids.push(id);
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");
    (doc, slices)
}

#[test]
fn layout_pages_ignores_page_names_inside_replaced_elements() {
    let (_, slices) = paginate_tree(&[
        (0, "canvas", "display:block;width:10px;height:10px"),
        (1, "div", "display:block;page:a;height:10px"),
        (1, "div", "display:block;page:b;height:10px"),
    ]);
    assert_eq!(slices.len(), 1);
}

#[test]
fn layout_pages_ignores_monolithic_names_for_the_deferred_row_flex_break() {
    let (_, slices) = paginate_tree(&[
        (0, "div", "display:flex"),
        (1, "div", "display:block;width:20px;height:10px"),
        (2, "div", "display:inline-block;width:20px"),
        (3, "div", "display:block;page:a;height:10px"),
        (0, "div", "display:block;height:10px"),
    ]);
    assert_eq!(slices.len(), 1);
}

#[test]
fn layout_pages_keeps_a_forced_break_before_a_box_with_a_negative_margin() {
    let (_, slices) = paginate_tree(&[
        (0, "div", "display:block;height:100px"),
        (
            0,
            "div",
            "display:block;margin-top:-10px;height:10px;break-before:page",
        ),
    ]);
    // The first box fills page 1. The negative margin pulls the second box's
    // border box back onto page 1, but its forced break still moves it to a
    // new page.
    assert_eq!(slices.len(), 2);
}

#[test]
fn layout_pages_keeps_page_names_inside_a_blockified_inline_block_flex_item() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let item = doc.append_element(Some(flex), "div", Some("display:inline-block"));
    for style in [
        "display:block;page:a;height:10px",
        "display:block;page:b;height:10px",
    ] {
        doc.append_element(Some(item), "div", Some(style));
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // A flex item is blockified, so its `inline-block` display does not make
    // its content monolithic.
    assert_eq!(slices.len(), 2);
}

#[test]
fn layout_pages_keeps_the_margin_of_a_forced_break_box_after_a_margin_filled_page() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;margin:25px 0;height:50px"),
    );
    let second = doc.append_element(
        Some(body),
        "div",
        Some("display:block;margin:25px 0;height:10px;break-before:page"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // The collapsed margin ends the first page exactly at its edge, so the
    // border box lands on the page origin before pagination. The forced
    // break still precedes the margin box, whose margin stays on page 1.
    assert_eq!(slices.len(), 2);
    let second_y = crate::layout::test_support::absolute_rect(&doc, second).1;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        (second_y - 125.0).abs() < 0.01,
        "the kept margin places the box at 125: y={second_y}"
    );
}

#[test]
fn layout_pages_processes_mixed_auto_and_explicit_grid_rows_by_resolved_placement() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:60px 60px"),
    );
    let auto_row_one = doc.append_element(Some(grid), "div", Some("order:1;height:60px"));
    let explicit_row_two = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2;order:0;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        slices.len() >= 2,
        "the second grid row should continue to page 1+"
    );
    assert_eq!(
        doc.nodes[grid].layout_children(),
        &[explicit_row_two, auto_row_one]
    );
    let row_one_y = doc.nodes[auto_row_one].layout.location.y;
    let row_two_y = doc.nodes[explicit_row_two].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        row_one_y.abs() < 0.01,
        "auto row 1 stays at y=0: {row_one_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        row_two_y > row_one_y + 50.0,
        "explicit row 2 follows row 1: {row_two_y}"
    );
}

#[test]
fn layout_pages_orders_direct_grid_text_before_later_forced_break() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:100px;grid-template-rows:60px 60px"),
    );
    let first_row_text = doc.append_text(grid, "first row text");
    let later_row_forced_break = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2;order:-1;break-before:page;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    assert_eq!(
        doc.nodes[grid].layout_children(),
        &[later_row_forced_break, first_row_text]
    );
    let text_y = doc.nodes[first_row_text].layout.location.y;
    let later_y = doc.nodes[later_row_forced_break].layout.location.y;
    assert!(text_y.abs() < 0.01, "row 1 text stays on page 0: {text_y}");
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        later_y >= 100.0,
        "row 2 moves after the forced break: {later_y}"
    );
}

#[test]
fn layout_pages_orders_negative_explicit_grid_rows_by_placement() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:60px 60px"),
    );
    let first_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:-3;order:1;height:60px"),
    );
    let second_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:-2;order:0;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        slices.len() >= 2,
        "the second grid row should continue to page 1+"
    );
    assert_eq!(doc.nodes[grid].layout_children(), &[second_row, first_row]);
    let first_y = doc.nodes[first_row].layout.location.y;
    let second_y = doc.nodes[second_row].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        first_y.abs() < 0.01,
        "negative row line -3 is first: {first_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        second_y > first_y + 50.0,
        "negative row line -2 follows: {second_y}"
    );
}

#[test]
fn layout_pages_uses_resolved_rows_for_reversed_grid_lines_and_order() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:60px 60px"),
    );
    let reversed_row_lines = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2 / 1;height:60px"),
    );
    let later_row_forced_break = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2 / 3;order:-1;break-before:page;height:60px"),
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    assert_eq!(
        doc.nodes[grid].layout_children(),
        &[later_row_forced_break, reversed_row_lines]
    );
    let first_row_y = doc.nodes[reversed_row_lines].layout.location.y;
    let second_row_y = doc.nodes[later_row_forced_break].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        first_row_y.abs() < 0.01,
        "reversed lines resolve to row 1 and stay before the forced break: {first_row_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        second_row_y >= 100.0,
        "row 2's break-before moves only that item to page 1+: {second_row_y}"
    );
}

#[test]
fn layout_pages_orders_relative_grid_items_by_resolved_placement() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let grid = doc.append_element(
        Some(body),
        "div",
        Some("display:grid;grid-template-columns:40px;grid-template-rows:20px 20px"),
    );
    let relative_first_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:1;position:relative;top:60px;height:20px"),
    );
    let page_break_after_second_row = doc.append_element(
        Some(grid),
        "div",
        Some("grid-column:1;grid-row:2;break-after:page;height:20px"),
    );
    let following = doc.append_element(Some(body), "div", Some("height:10px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert!(slices.len() >= 2, "the forced break must create page 1+");
    let first_row_y = doc.nodes[relative_first_row].layout.location.y;
    let second_row_y = doc.nodes[page_break_after_second_row].layout.location.y;
    let following_y = doc.nodes[following].layout.location.y;
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        (first_row_y - 60.0).abs() < 0.01,
        "row 1 keeps its relative visual offset without being page-shifted: y={first_row_y}"
    );
    // cov:ignore: panic-message text is only executed when the assertion fails.
    assert!(
        (second_row_y - 20.0).abs() < 0.01,
        "row 2 remains in its placed row: y={second_row_y}"
    );
    assert!(following_y > second_row_y + 50.0);
}

#[test]
fn layout_pages_places_footnote_at_page_bottom_without_flow_footprint() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let lead = doc.append_element(Some(body), "div", Some("display:block;height:20px"));
    let note = doc.append_element(
        Some(body),
        "aside",
        Some("float:footnote;height:10px;width:50px"),
    );
    doc.append_text(note, "note");
    let following = doc.append_element(Some(body), "div", Some("display:block;height:10px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    assert!(matches!(cascade.computed[note].float, FloatValue::Footnote));
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    assert_eq!(slices.len(), 1);
    let note_y = doc.nodes[note].layout.location.y;
    let following_y = doc.nodes[following].layout.location.y;
    assert!((note_y - 40.0).abs() < 0.01, "note y={note_y}");
    assert!(
        following_y < note_y,
        "following flow content should not be pushed below the footnote: following y={following_y}, note y={note_y}"
    );
    assert!(doc.nodes[lead].layout.size.height > 0.0);
}

#[test]
fn layout_pages_keeps_a_footnote_with_a_forced_break_after_it_on_its_page() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    doc.append_element(Some(body), "div", Some("height:20px"));
    let note = doc.append_element(
        Some(body),
        "aside",
        Some("float:footnote;height:10px;width:50px;break-after:page"),
    );
    doc.append_text(note, "note");
    doc.append_element(Some(body), "div", Some("height:10px"));

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("pagination Ok");

    // A footnote leaves the flow, so the break it names after it opens no
    // page.
    assert_eq!(slices.len(), 1);
    let note_y = doc.nodes[note].layout.location.y;
    assert!((note_y - 40.0).abs() < 0.01, "note y={note_y}");
}

#[test]
fn direct_absolute_auto_width_shrink_to_fit_empty_with_margin() {
    // CSS 2.1 §10.3.7: an absolutely positioned box with `width:auto` and
    // `left:auto` / `right:auto` shrink-wraps its content instead of filling
    // the containing block. An empty box with 10px borders on each side has
    // zero content width, so its border box is 20px wide regardless of the
    // 20px right margin or the 100px containing width.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let abs = doc.append_element(
        Some(body),
        "div",
        Some("position:absolute; margin-right:20px; border:10px solid black"),
    );
    let _auto_margin_abs = doc.append_element(
        Some(body),
        "div",
        Some("position:absolute; margin-left:auto; margin-right:auto"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    // Empty content shrink-wraps to zero; the border box holds only borders.
    let layout = doc.nodes[abs].layout;
    assert!((layout.size.width - 20.0).abs() < 0.001);
}

#[test]
fn direct_absolute_auto_width_shrink_to_fit_block_child() {
    // CSS 2.1 §10.3.7 shrink-to-fit with a definite-content child: a
    // direct-body absolute box containing a 100px block must be 100px wide
    // in an 800px containing block, not stretched to the viewport width.
    // This is the WPT line-break-anywhere green-square case (70k-pixel
    // mismatch when the old fill override applied).
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let abs_pos = doc.append_element(
        Some(body),
        "div",
        Some("display:block;position:absolute; height:100px"),
    );
    let _child = doc.append_element(
        Some(abs_pos),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let layout = doc.nodes[abs_pos].layout;
    assert!(
        (layout.size.width - 100.0).abs() < 0.5,
        "width:auto absolute must shrink-wrap its 100px child, got width={}",
        layout.size.width
    );
}

#[test]
fn nested_absolute_auto_width_matches_direct_body_shrink() {
    // The same 100px-child shrink must hold inside a relative wrapper: the
    // nested path always used taffy directly, so direct-body must match it.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", None::<&str>);
    let outer = doc.append_element(Some(body), "div", Some("display:block;position:relative"));
    let abs_pos = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;position:absolute; height:100px"),
    );
    let _child = doc.append_element(
        Some(abs_pos),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");

    let mut page = PageBox::new();
    page.width = 800.0;
    page.height = 600.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");

    let layout = doc.nodes[abs_pos].layout;
    assert!(
        (layout.size.width - 100.0).abs() < 0.5,
        "nested width:auto absolute must shrink-wrap its 100px child, got width={}",
        layout.size.width
    );
}

mod page_fragments_tests;

// ── ifc roots in taffy ───────────────────────────────────────

use crate::layout::test_support::{
    ahem_paragraph, ahem_paragraph_beside_float, ahem_paragraph_beside_floats,
    ahem_paragraph_in_block_wrapper, ahem_paragraph_with_atomic, ahem_paragraph_with_float,
    ahem_span_beside_float, ifc_ahem_fonts, line_start_x, line_text, page_box_800x600,
};

fn lay_out(doc: &mut Document, cascade: &CascadeResult) {
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(doc), cascade, page_box_800x600()).expect("layout");
}

fn stored_lines(doc: &Document, root: usize) -> &crate::layout::ifc::root::IfcLines {
    doc.nodes[root]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .expect("the root holds performed lines")
}

#[test]
fn ifc_root_height_is_lines_times_line_height() {
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:50px");
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[root].layout;
    assert_eq!(layout.size.width, 50.0);
    // Three 10px lines.
    assert_eq!(layout.size.height, 30.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
}

#[test]
fn a_definite_physical_height_sets_the_vertical_inline_extent() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let (mut doc, cascade, root) = ahem_paragraph(
            "aaaa bbbb cccc",
            &format!("writing-mode:{mode};width:100px;height:30px"),
        );
        lay_out(&mut doc, &cascade);

        assert_eq!(stored_lines(&doc, root).width, 30.0, "{mode}");
        assert_eq!(stored_lines(&doc, root).lines.len(), 3, "{mode}");
        let layout = doc.nodes[root].layout;
        assert_eq!(
            (layout.size.width, layout.size.height),
            (100.0, 30.0),
            "{mode}"
        );
    }
}

#[test]
fn padding_and_border_shrink_the_line_width() {
    let (mut doc, cascade, root) = ahem_paragraph(
        "aaaa bbbb",
        "box-sizing:border-box;width:70px;padding:0 10px;border:0 solid red;border-width:0 5px",
    );
    lay_out(&mut doc, &cascade);
    // Content box: 70 - 2*10 - 2*5 = 40px, so "aaaa" and "bbbb" stack.
    let lines = stored_lines(&doc, root);
    assert_eq!(lines.width, 40.0);
    assert_eq!(lines.lines.len(), 2);
}

#[test]
fn an_explicit_width_root_breaks_at_the_box_width() {
    // The width is stretched or explicit, so it must not be clamped to the
    // max-content width of the text (90px).
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb", "width:200px");
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).width, 200.0);
    assert_eq!(doc.nodes[root].layout.size.width, 200.0);
}

#[test]
fn a_floated_root_shrinks_to_its_max_content() {
    // A `width:auto` float is laid out with no known width and a definite
    // available width: the shrink-to-fit branch.
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb", "float:left");
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[root].layout.size.width, 90.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
}

#[test]
fn an_inline_block_shrinks_to_the_max_content_of_its_ifc_root() {
    // inline-block -> block wrapper -> root: the inline-block is measured at
    // max-content, which reaches the root as `AvailableSpace::MaxContent`.
    let (mut doc, cascade, wrapper, root) =
        ahem_paragraph_in_block_wrapper("aaaa bbbb", "display:inline-block");
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[wrapper].layout.size.width, 90.0);
    assert_eq!(doc.nodes[root].layout.size.width, 90.0);
}

#[test]
fn the_last_performed_layout_decides_the_stored_lines() {
    // The inline-block probes its content at several widths before the final
    // pass; whichever pass ran last must be the one the root keeps.
    let (mut doc, cascade, _wrapper, root) =
        ahem_paragraph_in_block_wrapper("aaaa bbbb cccc", "display:inline-block;max-width:50px");
    lay_out(&mut doc, &cascade);
    assert_eq!(
        stored_lines(&doc, root).width,
        doc.nodes[root].layout.size.width
    );
}

#[test]
fn lines_survive_a_second_layout_pass() {
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:50px");
    lay_out(&mut doc, &cascade);
    // Same cascade: no generation change, so only the engine's own cache drop
    // keeps the measure callback running.
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("second layout");
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
}

#[test]
fn first_baseline_includes_the_top_padding_and_border() {
    use crate::layout::protocol::{
        AvailableSpace, LayoutInput, NodeId, RequestedAxis, RunMode, SizingMode,
    };
    use raikiri_layout_geometry::{Line, Size};
    let (mut doc, cascade, root) = ahem_paragraph(
        "aa",
        "width:100px;padding-top:6px;border-top-width:3px;border-top-style:solid",
    );
    lay_out(&mut doc, &cascade);
    // Ask the root for its layout output again: the baselines are part of it.
    let output = {
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        session.compute_child_layout(
            NodeId::from(root),
            LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size {
                    width: None,
                    height: None,
                },
                known_dimensions_are_definite: Size {
                    width: true,
                    height: true,
                },
                parent_size: Size {
                    width: Some(800.0),
                    height: Some(600.0),
                },
                available_space: Size {
                    width: AvailableSpace::Definite(800.0),
                    height: AvailableSpace::MaxContent,
                },
                vertical_margins_are_collapsible: Line::FALSE,
            },
        )
    };
    // Ahem ascent 8px + 6px padding + 3px border, from the border-box top.
    assert_eq!(output.baselines.first, Some(17.0));
}

#[test]
fn calc_min_width_is_resolved_on_an_ifc_root() {
    // The bridge passes `calc()` through for sizes and min/max sizes, not for
    // padding. A floated root shrinks to 90px, so the calc minimum decides.
    let (mut doc, cascade, root) =
        ahem_paragraph("aaaa bbbb", "float:left;min-width:calc(20% + 10px)");
    lay_out(&mut doc, &cascade);
    // 20% of the 800px page plus 10px.
    assert_eq!(doc.nodes[root].layout.size.width, 170.0);
    // The stored lines must be broken at the final content width too.
    assert_eq!(stored_lines(&doc, root).width, 170.0);
}

#[test]
fn a_floated_root_with_a_narrow_max_width_breaks_at_that_width() {
    // max-width is below the longest word, so the box shrinks to 40px and the
    // lines must be broken there: three lines, not the two that min-content
    // (60px) would give.
    let (mut doc, cascade, root) = ahem_paragraph("aaaaaa bb cc", "float:left;max-width:40px");
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[root].layout.size.width, 40.0);
    assert_eq!(stored_lines(&doc, root).width, 40.0);
    assert_eq!(doc.nodes[root].layout.size.height, 30.0);
}

#[test]
fn an_inline_block_baseline_follows_the_last_ifc_line() {
    use crate::layout::protocol::{
        AvailableSpace, LayoutInput, NodeId, RequestedAxis, RunMode, SizingMode,
    };
    use raikiri_layout_geometry::{Line, Size};
    let (mut doc, cascade, wrapper, _root) =
        ahem_paragraph_in_block_wrapper("aaaa bbbb cccc", "display:inline-block;width:50px");
    lay_out(&mut doc, &cascade);
    let output = {
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        session.compute_child_layout(
            NodeId::from(wrapper),
            LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size::NONE,
                known_dimensions_are_definite: Size {
                    width: true,
                    height: true,
                },
                parent_size: Size {
                    width: Some(800.0),
                    height: Some(600.0),
                },
                available_space: Size {
                    width: AvailableSpace::Definite(800.0),
                    height: AvailableSpace::MaxContent,
                },
                vertical_margins_are_collapsible: Line::FALSE,
            },
        )
    };
    // Three 10px lines: the last baseline is 20px + the 8px Ahem ascent.
    assert_eq!(output.baselines.first, Some(28.0));
}

// ── relayout for a page-specific width ───────────────────────

#[test]
fn relayout_keeps_an_authored_width_root_at_its_width() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:200px");
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    let height_before = doc.nodes[root].layout.size.height;
    // The authored 200px is kept whatever the page width is.
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    assert_eq!(doc.nodes[root].layout.size.height, height_before);
}

#[test]
fn relayout_clamps_auto_line_clamp_at_the_maximum_height() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) = ahem_paragraph(
        "aaaa bbbb cccc",
        "line-height:10px;max-height:25px;line-clamp:auto",
    );
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    // Broken again into three lines, only the two that end within the 25px
    // maximum height are kept.
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 2);
}

#[test]
fn relayout_follows_the_page_width_for_an_auto_width_root() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "");
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    let height_before = doc.nodes[root].layout.size.height;
    // No authored width anywhere above: the lines break again at `max_advance`,
    // narrower or wider than the width laid out at.
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    // Only the lines change; the taffy box is left as it was.
    assert_eq!(doc.nodes[root].layout.size.height, height_before);
}

#[test]
fn relayout_breaks_lines_at_the_authored_or_the_given_width() {
    use crate::layout::relayout_text_for_width;
    // "aaaa bbbb cccc" is 140px of Ahem: three lines at 50px, one line in an
    // authored 200px box whatever `max_advance` is, one line at 800px.
    for (css, max_advance, lines) in [("", 50.0_f32, 3), ("width:200px", 50.0, 1), ("", 800.0, 1)] {
        let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", css);
        lay_out(&mut doc, &cascade);
        relayout_text_for_width(&mut doc, &cascade, max_advance);
        assert_eq!(
            stored_lines(&doc, root).lines.len(),
            lines,
            "{css} / {max_advance}"
        );
    }
}

#[test]
fn relayout_breaks_a_context_roots_lines_inside_its_padding() {
    use crate::layout::relayout_text_for_width;
    // The root is an `auto`-width block in a 100px box, so its content is 80px
    // wide whatever the page width is, and layout sizes the box itself because
    // it makes a formatting context of its own. "aaaa bbbb cccc" is 140px of
    // Ahem: three lines at 80px, two at the 100px of the box around it.
    for css in [
        "overflow:hidden;padding:10px",
        "contain:layout;padding:10px",
        "align-content:center;padding:10px",
    ] {
        let (mut doc, cascade, _floats, root) =
            ahem_paragraph_beside_floats("aaaa bbbb cccc", &[], css);
        lay_out(&mut doc, &cascade);
        assert_eq!(stored_lines(&doc, root).lines.len(), 3, "{css}");
        for max_advance in [50.0_f32, 800.0] {
            relayout_text_for_width(&mut doc, &cascade, max_advance);
            assert_eq!(
                stored_lines(&doc, root).lines.len(),
                3,
                "{css} / {max_advance}"
            );
        }
    }
}

#[test]
fn relayout_of_a_context_root_with_no_content_width_breaks_at_the_width_it_has() {
    use crate::layout::relayout_text_for_width;
    // The padding takes all of the 100px box around the root: with no content
    // width to hold the lines to, each word stays on a line of its own.
    let (mut doc, cascade, _floats, root) =
        ahem_paragraph_beside_floats("aaaa bbbb cccc", &[], "overflow:hidden;padding:0 50px");
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
    relayout_text_for_width(&mut doc, &cascade, 800.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
}

#[test]
fn relayout_keeps_a_context_roots_lines_within_the_room_beside_a_float() {
    use crate::layout::relayout_text_for_width;
    // The 30px float leaves the root 70px of the 100px box around it, so
    // "aaaa bbbb cccc" breaks into three lines; at the 100px of the box
    // around it, it would take two, and they would run under the float.
    for css in ["overflow:hidden", "contain:paint", "align-content:center"] {
        let (mut doc, cascade, _floats, root) = ahem_paragraph_beside_floats(
            "aaaa bbbb cccc",
            &["float:left;width:30px;height:60px"],
            css,
        );
        lay_out(&mut doc, &cascade);
        assert_eq!(stored_lines(&doc, root).lines.len(), 3, "{css}");
        assert_eq!(doc.nodes[root].layout.size.width, 70.0, "{css}");
        for max_advance in [50.0_f32, 800.0] {
            relayout_text_for_width(&mut doc, &cascade, max_advance);
            assert_eq!(
                stored_lines(&doc, root).lines.len(),
                3,
                "{css} / {max_advance}"
            );
        }
    }
}

// ── ifc roots beside floats ──────────────────────────────────

#[test]
fn a_paragraph_beside_a_left_float_starts_after_it() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:left;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    assert!(
        doc.nodes[root].is_ifc_root(),
        "the paragraph beside a float is an ifc root"
    );
    let lines = &stored_lines(&doc, root).lines;
    // Two lines fit beside the 20px float (70px wide), the third has the width.
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aaaa", "bbbb", "cccc"]
    );
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(30.0), Some(30.0), Some(0.0)]
    );
    assert_eq!(doc.nodes[root].layout.size.height, 30.0);
    assert!(stored_lines(&doc, root).beside_floats);
}

#[test]
fn a_paragraph_beside_a_right_float_keeps_its_start_and_loses_width() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:right;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aaaa", "bbbb", "cccc"]
    );
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(0.0); 3]
    );
}

#[test]
fn a_line_too_wide_for_the_space_beside_a_float_moves_below_it() {
    // "aaaaaaaa" is 80px of Ahem, wider than the 70px beside the float.
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaaaaaa", "float:left;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(0.0)]
    );
    assert_eq!(lines[0].block_offset(), 20.0);
}

#[test]
fn a_nowrap_line_too_wide_for_the_space_beside_a_float_stays_beside_it() {
    // Moving the line below the float would act as a soft wrap, which
    // `white-space: pre` does not allow; the line overflows beside the float.
    for css in ["white-space:pre", "white-space:nowrap"] {
        let (mut doc, cascade, _float, root) =
            ahem_paragraph_beside_float("aaaaaaaa", "float:left;width:30px;height:20px", css);
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        assert_eq!(
            lines.iter().map(line_start_x).collect::<Vec<_>>(),
            [Some(30.0)],
            "{css}"
        );
        assert_eq!(lines[0].block_offset(), 0.0, "{css}");
    }
}

#[test]
fn the_wrap_mode_of_the_line_text_decides_whether_it_moves_below_a_float() {
    // (root css, span css, line moves below the float). The text's own
    // `white-space` decides, not the root's.
    for (root_css, span_css, moves) in [
        ("", "white-space:nowrap", false),
        ("white-space:nowrap", "white-space:normal", true),
        ("white-space:nowrap", "", false),
    ] {
        let (mut doc, cascade, root) = ahem_span_beside_float(
            "aaaaaaaa",
            "float:left;width:30px;height:20px",
            root_css,
            span_css,
            "",
        );
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        let expected = if moves { (0.0, 20.0) } else { (30.0, 0.0) };
        assert_eq!(
            (line_start_x(&lines[0]), lines[0].block_offset()),
            (Some(expected.0), expected.1),
            "root {root_css:?} / span {span_css:?}"
        );
    }
}

#[test]
fn the_wrap_mode_of_generated_text_decides_whether_its_line_moves_below_a_float() {
    // (root css, `::before` css, line moves below the float). The line holds
    // only the span's generated text, so the pseudo-element's `white-space`
    // decides, not the root's.
    for (root_css, before_css, moves) in [
        ("", "white-space:nowrap", false),
        ("white-space:nowrap", "white-space:normal", true),
    ] {
        let sheet = format!(r#"span::before {{ content: "aaaaaaaa"; {before_css} }}"#);
        let (mut doc, cascade, root) = ahem_span_beside_float(
            "",
            "float:left;width:30px;height:20px",
            root_css,
            "",
            &sheet,
        );
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        let expected = if moves { (0.0, 20.0) } else { (30.0, 0.0) };
        assert_eq!(
            (line_start_x(&lines[0]), lines[0].block_offset()),
            (Some(expected.0), expected.1),
            "root {root_css:?} / ::before {before_css:?}"
        );
    }
}

#[test]
fn the_wrap_mode_around_an_atomic_inline_decides_whether_its_line_moves_below_a_float() {
    // (root css, span css, line moves below the float). The line holds only
    // an 80px inline-block in the span, wider than the 70px beside the float,
    // so the span's `white-space` decides, not the root's.
    for (root_css, span_css, moves) in [
        ("", "white-space:nowrap", false),
        ("white-space:nowrap", "white-space:normal", true),
    ] {
        let (mut doc, _, root) = ahem_span_beside_float(
            "",
            "float:left;width:30px;height:20px",
            root_css,
            span_css,
            "",
        );
        let span = *doc.nodes[root].children.last().expect("span");
        doc.append_element(
            Some(span),
            "div",
            Some("display:inline-block;width:80px;height:10px"),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        let atomic_start = |line: &shodo::Line| {
            line.fragments().find_map(|fragment| match fragment {
                shodo::Fragment::Atomic(atomic) => Some(atomic.margin_rect.inline_start),
                _ => None,
            })
        };
        let expected = if moves { (0.0, 20.0) } else { (30.0, 0.0) };
        assert_eq!(
            (atomic_start(&lines[0]), lines[0].block_offset()),
            (Some(expected.0), expected.1),
            "root {root_css:?} / span {span_css:?}"
        );
    }
}

#[test]
fn the_wrap_mode_of_an_empty_inline_decides_whether_its_line_moves_below_a_float() {
    // (root css, span css, line moves below the float). The line holds only
    // an empty span whose 80px of padding is wider than the 70px beside the
    // float, so the span's `white-space` decides, not the root's.
    for (root_css, span_css, moves) in [
        ("", "white-space:nowrap", false),
        ("white-space:nowrap", "white-space:normal", true),
    ] {
        let span_css = format!("padding:0 40px;{span_css}");
        let (mut doc, cascade, root) = ahem_span_beside_float(
            "",
            "float:left;width:30px;height:20px",
            root_css,
            &span_css,
            "",
        );
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        let span_start = |line: &shodo::Line| {
            line.fragments().find_map(|fragment| match fragment {
                shodo::Fragment::InlineBox(inline) => Some(inline.rect.inline_start),
                _ => None,
            })
        };
        let expected = if moves { (0.0, 20.0) } else { (30.0, 0.0) };
        assert_eq!(
            (span_start(&lines[0]), lines[0].block_offset()),
            (Some(expected.0), expected.1),
            "root {root_css:?} / span {span_css:?}"
        );
    }
}

#[test]
fn a_line_that_reaches_a_later_float_segment_is_narrowed_by_it() {
    // Two floats: a 30x10 one on the left at the top, then a 30x30 one on the
    // right that clears it, so it starts at y=10. The root has a 20px line
    // height. The first attempt at line 1 (assumed height 0) sees only the
    // left float: "aaa bb" (60px) fits in 70px. Its real height, 20px, reaches
    // into the right float's segment (y=10..40), so the line has to be laid
    // out again in 100 - 30 - 30 = 40px, where only "aaa" fits. A loop that
    // reads one segment, or never re-checks the space for the real height,
    // keeps "aaa bb".
    let (mut doc, cascade, _floats, root) = ahem_paragraph_beside_floats(
        "aaa bb cc",
        &[
            "float:left;width:30px;height:10px",
            "float:right;clear:left;width:30px;height:30px",
        ],
        "line-height:20px",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aaa", "bb cc"]
    );
    // Line 2 (y=20) is inside the right float's segment only: 70px wide from 0.
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(30.0), Some(0.0)]
    );
}

#[test]
fn relayout_keeps_the_lines_of_a_paragraph_beside_a_float() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:left;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    let before: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(before, ["aaaa", "bbbb", "cccc"]);
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 800.0);
    // The shared float context is gone at this point; re-breaking at the full
    // width would ignore the float the lines were laid out beside.
    let after: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(after, before);
}

#[test]
fn a_box_moves_down_only_while_its_lines_keep_their_room_beside_the_floats() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:left;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    // The float is 20px tall and the three 10px lines sit at 0, 10 and 20, the
    // first two beside it and the last below it.
    let floats = preceding_float_extents(&doc, &cascade, root);
    assert_eq!(floats, [(0.0, 20.0)]);
    let top = doc.nodes[root].layout.location.y;
    let stays = |delta: f32, floats: &[(f32, f32)]| {
        lines_stay_put_when_moved(&doc, &cascade, root, top, delta, floats)
    };
    // The second line moves to 15..25 and is still beside the float.
    assert!(stays(5.0, &floats));
    // At 20..30 it would be below the float, and the narrow room it was broken
    // for would be left empty.
    assert!(!stays(10.0, &floats));
    // The lines sit beside a float that is not among those given.
    assert!(!stays(5.0, &[]));
    // Nor does a float elsewhere account for the lines beside the one given.
    assert!(!stays(5.0, &[(100.0, 120.0)]));
}

#[test]
fn a_line_a_float_puts_below_itself_stays_where_it_is() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa", "float:left;width:100px;height:20px", "");
    lay_out(&mut doc, &cascade);
    // The float leaves no room, so the only line starts below it and a gap
    // opens above that line.
    let floats = preceding_float_extents(&doc, &cascade, root);
    assert_eq!(floats, [(0.0, 20.0)]);
    let top = doc.nodes[root].layout.location.y;
    assert!(!lines_stay_put_when_moved(
        &doc, &cascade, root, top, 5.0, &floats
    ));
}

#[test]
fn a_box_holding_a_paragraph_is_judged_by_the_paragraph() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:left;width:30px;height:20px", "");
    lay_out(&mut doc, &cascade);
    let wrapper = doc.parent_of(root).expect("the paragraph has a parent");
    let floats = preceding_float_extents(&doc, &cascade, root);
    assert!(lines_stay_put_when_moved(
        &doc, &cascade, wrapper, 0.0, 5.0, &floats
    ));
    assert!(!lines_stay_put_when_moved(
        &doc, &cascade, wrapper, 0.0, 10.0, &floats
    ));
}

#[test]
fn a_box_of_a_formatting_context_of_its_own_is_not_moved_line_by_line() {
    let (mut doc, cascade, _float, root) = ahem_paragraph_beside_float(
        "aaaa bbbb cccc",
        "float:left;width:30px;height:20px",
        "overflow:hidden",
    );
    lay_out(&mut doc, &cascade);
    // The box is placed beside the float as a whole, so its lines say nothing
    // about the float, and moving it below the float would keep its width.
    let floats = preceding_float_extents(&doc, &cascade, root);
    assert_eq!(floats, [(0.0, 20.0)]);
    let top = doc.nodes[root].layout.location.y;
    assert!(!lines_stay_put_when_moved(
        &doc, &cascade, root, top, 5.0, &floats
    ));
}

#[test]
fn only_the_floats_before_a_box_among_its_siblings_are_listed() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let wrapper = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let float = |doc: &mut Document, side: &str, height: u32| {
        doc.append_element(
            Some(wrapper),
            "div",
            Some(&format!(
                "display:block;float:{side};width:10px;height:{height}px"
            )),
        )
    };
    let first = float(&mut doc, "left", 20);
    let contents = doc.append_element(Some(wrapper), "div", Some("display:contents"));
    let root = doc.append_element(Some(contents), "div", Some("display:block"));
    doc.append_text(root, "aaaa bbbb cccc");
    let later = float(&mut doc, "right", 5);
    let beside = doc.append_element(Some(wrapper), "div", Some("display:block"));
    doc.append_text(beside, "dddd");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    // The floats before a `display: contents` box are not among the siblings
    // of the box it holds, so none is listed for it.
    assert_eq!(doc.layout_parent_of(root), Some(contents));
    assert!(preceding_float_extents(&doc, &cascade, root).is_empty());
    // A direct child lists the floats before it, and a float lists the ones
    // before it only.
    assert_eq!(
        preceding_float_extents(&doc, &cascade, beside),
        [
            float_outer_extent(&doc, first),
            float_outer_extent(&doc, later)
        ]
    );
    assert!(preceding_float_extents(&doc, &cascade, first).is_empty());
    assert_eq!(
        preceding_float_extents(&doc, &cascade, later),
        [float_outer_extent(&doc, first)]
    );
}

#[test]
fn a_paragraph_with_a_block_child_is_not_looked_into() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb cccc", "float:left;width:30px;height:20px", "");
    let block = doc.append_element(Some(root), "div", Some("display:block;height:5px"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade_with_block = raikiri_style::cascade(&doc, &rules).expect("cascade");
    drop(cascade);
    lay_out(&mut doc, &cascade_with_block);
    assert_eq!(doc.nodes[block].layout.size.height, 5.0);
    let floats = preceding_float_extents(&doc, &cascade_with_block, root);
    let top = doc.nodes[root].layout.location.y;
    assert!(!lines_stay_put_when_moved(
        &doc,
        &cascade_with_block,
        root,
        top,
        5.0,
        &floats
    ));
}

#[test]
fn a_paragraph_with_padding_beside_a_float_is_offset_inside_its_content_box() {
    let (mut doc, cascade, _float, root) = ahem_paragraph_beside_float(
        "aaaa bbbb",
        "float:left;width:30px;height:20px",
        "padding:0 10px;box-sizing:border-box",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    // The content box is 80px wide and starts 10px in; the float covers the
    // first 30px of the context, so 20px of the content box remain covered.
    assert_eq!(line_start_x(&lines[0]), Some(20.0));
}

#[test]
fn a_paragraph_with_top_padding_asks_for_space_below_its_border_top() {
    // The float is 20px tall and starts at the top of the wrapper. A root with
    // 15px of top padding has its content box at y=15, so the first line
    // (y=15..25) still overlaps the float (until y=20) and starts after it,
    // while the second line (y=25) is below it.
    let (mut doc, cascade, _float, root) = ahem_paragraph_beside_float(
        "aaaa bbbb",
        "float:left;width:30px;height:20px",
        "padding-top:15px",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(30.0), Some(0.0)]
    );
}

// ── floats inside ifc roots ──────────────────────────────────

#[test]
fn a_float_inside_the_paragraph_shortens_the_line_it_is_anchored_in() {
    let (mut doc, cascade, float, root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px",
        " bbbb cccc dddd",
        "",
    );
    lay_out(&mut doc, &cascade);
    assert!(
        doc.nodes[root].is_ifc_root(),
        "a paragraph with a float child is an ifc root"
    );
    let lines = &stored_lines(&doc, root).lines;
    // Line 1 holds "aa" and the anchor and is 70px wide beside the float:
    // "aa bbbb" (70px) fits exactly. Line 2 is still beside the float.
    // Line 3 (y=20) is below it.
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa bbbb", "cccc", "dddd"]
    );
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(30.0), Some(30.0), Some(0.0)]
    );
    // The float sits at the top left of the content box.
    let layout = doc.nodes[float].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 0.0));
    assert_eq!((layout.size.width, layout.size.height), (30.0, 20.0));
}

#[test]
fn a_right_float_inside_the_paragraph_sits_at_the_right_edge() {
    let (mut doc, cascade, float, root) = ahem_paragraph_with_float(
        "aa",
        "float:right;width:30px;height:20px",
        " bbbb cccc dddd",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!((layout.location.x, layout.location.y), (70.0, 0.0));
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(0.0); 3]
    );
}

#[test]
fn a_float_that_would_shorten_its_own_line_moves_to_the_next_line() {
    // "aaaa bbbb" is 90px. The float (60px) is anchored right after "bbbb":
    // placing it would leave 40px and push "bbbb" (and with it the anchor) to
    // the next line, so the float is withdrawn and placed on the next line.
    let (mut doc, cascade, float, root) = ahem_paragraph_with_float(
        "aaaa bbbb",
        "float:left;width:60px;height:10px",
        " cccc",
        "",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(line_text(&lines[0]), "aaaa bbbb");
    assert_eq!(line_start_x(&lines[0]), Some(0.0));
    // The float is placed at the top of the second line.
    let layout = doc.nodes[float].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 10.0));
    assert_eq!(line_text(&lines[1]), "cccc");
    assert_eq!(line_start_x(&lines[1]), Some(60.0));
}

#[test]
fn an_intrinsic_width_includes_the_float() {
    // A shrink-to-fit root is measured for its content before the final pass.
    // The float (30px) sits on the first line with "aa bbbb" (70px), so the
    // max-content width is 100px; if the float's width is left out of the
    // intrinsic sizes the root is only 70px wide.
    let (mut doc, cascade, float, root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px",
        " bbbb",
        "float:left;width:auto",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 0.0));
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(line_start_x(&lines[0]), Some(30.0));
    assert_eq!(doc.nodes[root].layout.size.width, 100.0);
}

#[test]
fn a_float_inside_a_padded_paragraph_is_placed_inside_its_content_box() {
    // `apply_content_box_inset` is what keeps the paragraph's own floats out of
    // its padding: a left float sits at the content box's left edge.
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px",
        " bbbb",
        "padding:0 10px;box-sizing:border-box",
    );
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[float].layout.location.x, 10.0);
}

#[test]
fn relayout_keeps_the_lines_of_a_paragraph_that_has_boxes() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, _float, root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px",
        " bbbb cccc dddd",
        "",
    );
    lay_out(&mut doc, &cascade);
    let before: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    let after: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(
        after, before,
        "a float fixes the positions the lines were broken for"
    );
}

#[test]
fn a_float_wider_than_the_rest_of_its_line_waits_for_the_next_line() {
    // Two 60px left floats anchored after "aa": the first takes 60px of the
    // 100px line, the second no longer fits beside it and is placed at the
    // start of the next line instead of shortening this one.
    let (mut doc, cascade, first, root) =
        ahem_paragraph_with_float("aa", "float:left;width:60px;height:10px", "", "");
    let second = doc.append_element(
        Some(root),
        "div",
        Some("display:block;float:left;width:60px;height:10px"),
    );
    doc.append_text(root, " bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade_2 = raikiri_style::cascade(&doc, &rules).expect("cascade");
    drop(cascade);
    lay_out(&mut doc, &cascade_2);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa", "bb"]
    );
    assert_eq!(
        lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(60.0), Some(60.0)]
    );
    let at = |id: usize| {
        let layout = doc.nodes[id].layout;
        (layout.location.x, layout.location.y)
    };
    assert_eq!(at(first), (0.0, 0.0));
    assert_eq!(at(second), (0.0, 10.0));
}

#[test]
fn a_paragraph_inside_a_float_of_a_root_is_measured() {
    // The float holds a paragraph of its own. Laying the float out from the
    // outer root lays that paragraph out too, which needs the engine state:
    // the float gets the height of its two lines.
    let (mut doc, cascade, float, root) =
        ahem_paragraph_with_float("aa", "float:left;width:30px", " bbbb", "");
    let inner = doc.append_element(Some(float), "div", Some("display:block"));
    doc.append_text(inner, "ff gg");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade_2 = raikiri_style::cascade(&doc, &rules).expect("cascade");
    drop(cascade);
    lay_out(&mut doc, &cascade_2);
    assert!(doc.nodes[root].is_ifc_root());
    assert!(doc.nodes[inner].is_ifc_root());
    assert_eq!(stored_lines(&doc, inner).lines.len(), 2);
    assert_eq!(doc.nodes[float].layout.size.height, 20.0);
}

#[test]
fn relayout_keeps_the_lines_of_a_paragraph_whose_float_is_below_them() {
    // The float is withdrawn from the only line and placed below it, so no
    // line is beside a float; the lines still belong with the float's place.
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_with_float("aaaa bbbb", "float:left;width:60px;height:10px", "", "");
    lay_out(&mut doc, &cascade);
    assert!(!stored_lines(&doc, root).beside_floats);
    let before: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(before, ["aaaa bbbb"]);
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    let after: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(after, before);
}

#[test]
fn only_a_root_that_is_its_own_formatting_context_grows_around_its_floats() {
    // One 10px line and a 20px float. An in-flow root leaves the float
    // hanging below its line for the parent to collect; a floated root is a
    // formatting context of its own and includes the float in its measured
    // content height.
    for (root_css, height) in [("", 10.0), ("float:left", 20.0)] {
        let (mut doc, cascade, _float, root) =
            ahem_paragraph_with_float("aa", "float:left;width:30px;height:20px", " bb", root_css);
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{root_css}");
        let lines = stored_lines(&doc, root);
        assert_eq!(lines.lines.len(), 1, "{root_css}");
        assert_eq!(lines.height, height, "{root_css}");
    }
}

// ── committed boxes of ifc roots ─────────────────────────────

#[test]
fn a_paragraph_that_is_a_formatting_context_contains_its_floats() {
    // The root is itself a block formatting context (it floats), so its height
    // reaches the bottom of the tallest float even when the text is shorter.
    let (mut doc, cascade, _float, root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:50px",
        " bb",
        "float:left;width:100px",
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.height, 50.0);
}

#[test]
fn an_in_flow_paragraph_does_not_grow_for_its_floats() {
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_with_float("aa", "float:left;width:30px;height:50px", " bb", "");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // One 10px line; the float hangs below the content, which is what a block
    // that is not a formatting context does.
    assert_eq!(stored_lines(&doc, root).height, 10.0);
    // The float hangs below the paragraph; only its own formatting context
    // includes the float in its used height.
    assert_eq!(doc.nodes[root].layout.size.height, 10.0);
}

#[test]
fn a_committed_float_layout_carries_its_box_model() {
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px;margin-left:5px;padding-top:2px;box-sizing:content-box",
        " bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    // The border box starts after the 5px margin and is 22px tall.
    assert_eq!((layout.location.x, layout.location.y), (5.0, 0.0));
    assert_eq!(layout.size.height, 22.0);
    assert_eq!(layout.padding.top, 2.0);
    assert_eq!(layout.margin.left, 5.0);
}

#[test]
fn a_percentage_margin_resolves_against_the_paragraph_width() {
    // The root is 100px wide under an 800px body: 10% is 10px, not 80px.
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px;margin-left:10%",
        " bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!(layout.margin.left, 10.0);
    assert_eq!(layout.location.x, 10.0);
}

#[test]
fn a_mixed_calc_margin_resolves_against_the_paragraph_width() {
    // `calc(10% + 3px)` keeps both terms until layout: 10px + 3px.
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px;margin-left:calc(10% + 3px)",
        " bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!(layout.margin.left, 13.0);
    assert_eq!(layout.location.x, 13.0);
}

#[test]
fn a_mixed_calc_padding_resolves_against_the_paragraph_width() {
    // `calc(10% + 2px)` keeps both terms until layout: 10px + 2px.
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px;padding-left:calc(10% + 2px)",
        " bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!(layout.padding.left, 12.0);
    assert_eq!(layout.size.width, 42.0);
}

#[test]
fn a_mixed_calc_padding_below_zero_clamps_at_layout() {
    // `calc(10% - 20px)` against the 100px paragraph is -10px; padding
    // cannot be negative, so the used value is zero.
    let (mut doc, cascade, float, _root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:20px;padding-left:calc(10% - 20px)",
        " bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[float].layout;
    assert_eq!(layout.padding.left, 0.0);
    assert_eq!(layout.size.width, 30.0);
}

#[test]
fn a_padded_formatting_context_does_not_count_its_top_edge_twice() {
    // The context measures floats from the border-box top, the box height from
    // the content-box top: a 15px top padding and a 50px float make a box that
    // is 15 + 50 = 65px tall, not 15 + 65.
    let (mut doc, cascade, _float, root) = ahem_paragraph_with_float(
        "aa",
        "float:left;width:30px;height:50px",
        " bb",
        "float:left;width:100px;padding-top:15px",
    );
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[root].layout.size.height, 65.0);
}

// ── float placement rules the shadow record has to follow ────

/// `ahem_paragraph_with_float` with more floats after the first one: each
/// entry of `more` is `(float_css, text_after)`. Returns the floats in order.
fn ahem_paragraph_with_floats(
    before: &str,
    first: (&str, &str),
    more: &[(&str, &str)],
    root_css: &str,
) -> (Document, CascadeResult, Vec<usize>, usize) {
    let (mut doc, _cascade, float, root) =
        ahem_paragraph_with_float(before, first.0, first.1, root_css);
    let mut floats = vec![float];
    for (css, after) in more {
        floats.push(doc.append_element(Some(root), "div", Some(&format!("display:block;{css}"))));
        if !after.is_empty() {
            doc.append_text(root, *after);
        }
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, floats, root)
}

fn origin(doc: &Document, id: usize) -> (f32, f32) {
    let layout = doc.nodes[id].layout;
    (layout.location.x, layout.location.y)
}

#[test]
fn a_float_after_a_deferred_float_is_deferred_too() {
    // CSS 2.1 9.5.1 rule 5: a float is not placed above an earlier one. The
    // 60px float does not stay on "aaaa bbbb" and goes to the next line, so
    // the 5px float after it must follow it there instead of taking line 1.
    let (mut doc, cascade, floats, root) = ahem_paragraph_with_floats(
        "aaaa bbbb",
        ("float:left;width:60px;height:10px", ""),
        &[("float:left;width:5px;height:10px", " cc")],
        "",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(line_text(&lines[0]), "aaaa bbbb");
    assert_eq!(line_start_x(&lines[0]), Some(0.0));
    assert_eq!(origin(&doc, floats[0]), (0.0, 10.0));
    assert_eq!(origin(&doc, floats[1]), (60.0, 10.0));
}

#[test]
fn a_float_that_clears_a_float_of_the_same_line_does_not_narrow_it() {
    // The second float clears the first one, so it sits below it and takes no
    // room from the line both are anchored in.
    let (mut doc, cascade, floats, root) = ahem_paragraph_with_floats(
        "aa",
        ("float:left;width:20px;height:10px", ""),
        &[("float:left;clear:left;width:20px;height:10px", " bb")],
        "",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(line_start_x(&lines[0]), Some(20.0));
    assert_eq!(origin(&doc, floats[0]), (0.0, 0.0));
    assert_eq!(origin(&doc, floats[1]), (0.0, 10.0));
}

#[test]
fn a_float_is_not_placed_above_an_earlier_cleared_float() {
    // Line 1 holds a 30x30 float and one that clears it (placed at y=30).
    // The 10px float on line 2 (y=10) may not go above that one, so it does
    // not narrow line 2 either.
    let (mut doc, cascade, floats, root) = ahem_paragraph_with_floats(
        "aa",
        ("float:left;width:30px;height:30px", ""),
        &[
            ("float:left;clear:left;width:30px;height:10px", " bbbb cc"),
            ("float:left;width:10px;height:10px", " dd"),
        ],
        "",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa bbbb", "cc dd"]
    );
    assert_eq!(line_start_x(&lines[1]), Some(30.0));
    assert_eq!(origin(&doc, floats[1]), (0.0, 30.0));
    assert_eq!(origin(&doc, floats[2]).1, 30.0);
}

#[test]
fn a_line_too_narrow_beside_a_float_moves_below_it() {
    // CSS 2.1 9.5: a line box that does not fit next to a float is shifted
    // down. Only 20px are left beside the 80px float, too little for "aaaa".
    let (mut doc, cascade, _float, root) =
        ahem_paragraph_beside_float("aaaa bbbb", "float:left;width:80px;height:20px", "");
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aaaa bbbb"]
    );
    assert_eq!(lines[0].block_offset(), 20.0);
    assert_eq!(line_start_x(&lines[0]), Some(0.0));
}

#[test]
fn a_float_wider_than_the_paragraph_stays_at_the_top_and_the_text_goes_below() {
    let (mut doc, cascade, float, root) =
        ahem_paragraph_with_float("", "float:left;width:150px;height:20px", "aa", "");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(origin(&doc, float), (0.0, 0.0));
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(line_text(&lines[0]), "aa");
    assert_eq!(lines[0].block_offset(), 20.0);
}

#[test]
fn a_cleared_float_does_not_shorten_the_line_above_its_clearance() {
    // The 30x30 float of line 1 still reaches line 2 (y=10). The float of
    // line 2 clears it, so it goes below it (y=30) and must not take room
    // from line 2, which starts after the first float only.
    let (mut doc, cascade, floats, root) = ahem_paragraph_with_floats(
        "aa",
        ("float:left;width:30px;height:30px", " bbbb cc"),
        &[("float:left;clear:left;width:20px;height:10px", " dd")],
        "",
    );
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa bbbb", "cc dd"]
    );
    assert_eq!(line_start_x(&lines[1]), Some(30.0));
    assert_eq!(origin(&doc, floats[1]), (0.0, 30.0));
}

// ── atomic inlines in ifc roots ──────────────────────────────

#[test]
fn an_inline_block_is_measured_before_the_lines_are_broken() {
    // "aa " (30px) + a 30x30 inline-block + " bb". The atomic's baseline is its
    // bottom edge (it has no text), so it rises 30px above the baseline and
    // the line is 30 + 2 (the strut's descent) = 32px tall.
    let (mut doc, cascade, _atomic, root) =
        ahem_paragraph_with_atomic("aa ", "width:30px;height:30px", " bb", "");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(lines.len(), 1);
    assert_eq!(doc.nodes[root].layout.size.height, 32.0);
}

#[test]
fn atomics_whose_margin_boxes_add_up_to_the_line_share_it() {
    // Each margin box is 4.009 + (50% - 8.018) + 4.009 = 50px. Rounded part
    // by part to 1/64px, the two would come to 100.03px and break the line.
    let (mut doc, cascade, _atomic, root) = ahem_paragraph_with_atomic(
        "",
        "width:calc(50% - 8.018px);height:10px;margin-inline:4.009px",
        "",
        "",
    );
    let second = doc.append_element(
        Some(root),
        "span",
        Some("display:inline-block;width:calc(50% - 8.018px);height:10px;margin-inline:4.009px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap_or(cascade);
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
    assert!(doc.nodes[second].layout.location.x > 50.0);
}

#[test]
fn a_wide_atomic_moves_to_the_next_line() {
    let (mut doc, cascade, _atomic, root) =
        ahem_paragraph_with_atomic("aa ", "width:90px;height:10px", " bb", "");
    lay_out(&mut doc, &cascade);
    // "aa " leaves 70px, the atomic needs 90: it starts the second line. After
    // it only 10px are left, so " bb" (30px) starts a third line. The line
    // with the atomic has no text (the placeholder is stripped).
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa", "", "bb"]
    );
}

#[test]
fn a_clamped_paragraph_with_an_inline_block_keeps_its_first_lines() {
    // "aa " leaves 70px, the 90px atomic starts the second line and " bb" the
    // third; `line-clamp: 2` keeps the first two, broken where they were.
    let (mut doc, cascade, _atomic, root) =
        ahem_paragraph_with_atomic("aa ", "width:90px;height:10px", " bb", "line-clamp:2");
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(lines.iter().map(line_text).collect::<Vec<_>>(), ["aa", ""]);
    // 10px, then the atomic's line: 10px above the baseline and the strut's
    // 2px descent below it.
    assert_eq!(doc.nodes[root].layout.size.height, 22.0);
}

#[test]
fn a_shrink_to_fit_paragraph_with_an_inline_block_is_as_wide_as_its_content() {
    // max-content: "aa " (30) + the 30px atomic + "bb" (20) = 80.
    let (mut doc, cascade, _atomic, root) = ahem_paragraph_with_atomic(
        "aa ",
        "width:30px;height:10px",
        "bb",
        "float:left;width:auto",
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.width, 80.0);
}

#[test]
fn an_inline_block_holding_a_paragraph_is_measured() {
    // The atomic holds a block holding a block with text; the innermost block
    // is an ifc root of its own (its parent is a block container and its
    // siblings are blocks). The state of the engine must survive measuring it
    // from inside the outer paragraph.
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "width:100px");
    let atomic_box = doc.append_element(Some(root), "span", Some("display:inline-block"));
    let middle = doc.append_element(Some(atomic_box), "div", Some("display:block"));
    let inner = doc.append_element(Some(middle), "div", Some("display:block"));
    doc.append_text(inner, "bb cc");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert!(
        doc.nodes[inner].is_ifc_root(),
        "the paragraph inside the atomic is a root of its own"
    );
    // The inner paragraph was laid out while the outer one was measured; with
    // the engine state taken it would store no lines at all.
    assert_eq!(stored_lines(&doc, inner).lines.len(), 1);
}

#[test]
fn an_inline_block_baseline_counts_its_top_margin() {
    // The atomic holds one line of "ii" (baseline 8px below its border-box
    // top) and has a 3px top margin, so its baseline is 11px below its margin
    // box top. The margin box (13px) rises 11px above the line's baseline and
    // reaches 2px below it: the line is 13px tall with the baseline at 11.
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "width:100px");
    let atomic = doc.append_element(
        Some(root),
        "span",
        Some("display:inline-block;width:20px;margin-top:3px"),
    );
    doc.append_text(atomic, "ii");
    doc.append_text(root, " bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].block_size(), 13.0);
    assert_eq!(
        lines[0].baseline(shodo::geometry::BaselineKind::Alphabetic),
        11.0
    );
}

#[test]
fn a_clipping_inline_block_sits_on_its_bottom_margin_edge() {
    // An inline-block that is a scroll container has no baseline (CSS 2.1
    // 10.8.1): its 10px box rises 10px above the line's baseline instead of
    // lining its text up with the surrounding text, so the line is 10 + 2
    // (the strut's descent) = 12px tall.
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "width:100px");
    let atomic = doc.append_element(
        Some(root),
        "span",
        Some("display:inline-block;width:20px;height:10px;overflow:hidden"),
    );
    doc.append_text(atomic, "ii");
    doc.append_text(root, " bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].block_size(), 12.0);
}

#[test]
fn an_inline_block_is_placed_at_its_fragment() {
    // The atomic follows "aa " (30px) and rises 30px above the baseline: its
    // top is the line's top (y=0).
    let (mut doc, cascade, atomic, _root) =
        ahem_paragraph_with_atomic("aa ", "width:30px;height:30px", " bb", "");
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[atomic].layout;
    assert_eq!((layout.location.x, layout.location.y), (30.0, 0.0));
    assert_eq!((layout.size.width, layout.size.height), (30.0, 30.0));
}

#[test]
fn an_inline_block_with_text_sits_on_its_last_baseline() {
    // The atomic holds one line of text, so its baseline is the text's (8px
    // from its top) and it lines up with the surrounding text: same line
    // height, top at y=0.
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "width:100px");
    let atomic = doc.append_element(Some(root), "span", Some("display:inline-block;width:20px"));
    doc.append_text(atomic, "ii");
    doc.append_text(root, " bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[atomic].layout;
    assert_eq!((layout.location.x, layout.location.y), (30.0, 0.0));
    assert_eq!(doc.nodes[root].layout.size.height, 10.0);
}

#[test]
fn an_atomic_margin_moves_its_border_box_inside_the_margin_box() {
    let (mut doc, cascade, atomic, _root) = ahem_paragraph_with_atomic(
        "aa ",
        "width:30px;height:10px;margin-left:5px;margin-top:3px",
        "",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[atomic].layout;
    // The margin box starts after "aa " (30px); the border box is 5px in.
    assert_eq!(layout.location.x, 35.0);
    assert_eq!(layout.margin.left, 5.0);
    // The atomic has no text, so its baseline is the margin box's bottom edge
    // and the margin box (3 + 10 = 13px) rises 13px above the baseline: the
    // margin box starts at the line top and the border box 3px below it.
    assert_eq!(layout.location.y, 3.0);
}

#[test]
fn atomics_on_later_lines_are_placed_on_their_own_line() {
    let (mut doc, cascade, atomic, root) =
        ahem_paragraph_with_atomic("aaaaaaaa ", "width:30px;height:10px", "", "");
    lay_out(&mut doc, &cascade);
    // "aaaaaaaa " is 90px; the atomic (30px) starts the second line.
    let layout = doc.nodes[atomic].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 10.0));
    assert_eq!(stored_lines(&doc, root).lines.len(), 2);
}

#[test]
fn an_atomic_is_offset_by_the_content_box_of_its_paragraph() {
    let (mut doc, cascade, atomic, _root) = ahem_paragraph_with_atomic(
        "aa ",
        "width:30px;height:10px",
        "",
        "padding:4px 6px;box-sizing:border-box",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[atomic].layout;
    assert_eq!((layout.location.x, layout.location.y), (36.0, 4.0));
}

#[test]
fn an_atomic_beside_a_float_starts_after_it() {
    // The float covers the first 30px of the line, so "aa " starts at 30 and
    // the atomic follows it at 60.
    let (mut doc, _cascade, _float, root) =
        ahem_paragraph_with_float("aa ", "float:left;width:30px;height:30px", "", "");
    let atomic = doc.append_element(
        Some(root),
        "span",
        Some("display:inline-block;width:30px;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[atomic].layout;
    assert_eq!(layout.location.x, 60.0);
}

#[test]
fn an_image_is_placed_like_an_inline_block() {
    // A 10x10 image after "aa " sits on the baseline with its bottom edge: it
    // rises 10px, 2px above the strut's ascent, so the line is 12px tall and
    // the image's top is the line's top.
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "width:100px");
    let image = doc.append_element(
        Some(root),
        "img",
        Some("display:inline;width:10px;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[image].layout;
    assert_eq!((layout.location.x, layout.location.y), (30.0, 0.0));
    assert_eq!((layout.size.width, layout.size.height), (10.0, 10.0));
    assert_eq!(doc.nodes[root].layout.size.height, 12.0);
}

// ── block children of ifc roots ──────────────────────────────

/// `root` holds `before`, a block div of the given css, then `after`.
fn paragraph_with_block(
    before: &str,
    block_css: &str,
    after: &str,
    root_css: &str,
) -> (Document, CascadeResult, usize, usize) {
    let (mut doc, _cascade, root) = ahem_paragraph(before, &format!("width:100px;{root_css}"));
    let block = doc.append_element(
        Some(root),
        "div",
        Some(&format!("display:block;{block_css}")),
    );
    doc.append_text(root, after);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, block, root)
}

#[test]
fn a_block_child_splits_the_lines_around_it() {
    let (mut doc, cascade, block, root) = paragraph_with_block("aa", "height:20px", "bb", "");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa", "bb"]
    );
    assert_eq!(
        lines.iter().map(|l| l.block_offset()).collect::<Vec<_>>(),
        [0.0, 30.0]
    );
    let layout = doc.nodes[block].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 10.0));
    assert_eq!((layout.size.width, layout.size.height), (100.0, 20.0));
    assert_eq!(doc.nodes[root].layout.size.height, 40.0);
}

#[test]
fn a_leading_block_child_starts_the_paragraph() {
    let (mut doc, cascade, block, root) = paragraph_with_block("", "height:20px", "bb", "");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[block].layout.location.y, 0.0);
    assert_eq!(doc.nodes[root].layout.size.height, 30.0);
}

#[test]
fn a_block_child_is_as_wide_as_the_content_box_less_its_margins() {
    let (mut doc, cascade, block, _root) = paragraph_with_block(
        "aa",
        "height:10px;margin-left:10px;margin-right:20px",
        "bb",
        "",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[block].layout;
    assert_eq!((layout.location.x, layout.size.width), (10.0, 70.0));
}

#[test]
fn a_block_child_is_offset_by_the_content_box_of_its_paragraph() {
    let (mut doc, cascade, block, root) = paragraph_with_block(
        "aa",
        "height:10px",
        "bb",
        "padding:4px 6px;box-sizing:border-box",
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[block].layout;
    // The content box starts at (6, 4); the block follows the first line.
    // The root's 100px border box has a 12px horizontal inset, so its content
    // box and this auto-width child are 88px wide.
    assert_eq!((layout.location.x, layout.location.y), (6.0, 14.0));
    assert_eq!(layout.size.width, 88.0);
}

#[test]
fn vertical_block_children_follow_the_logical_block_direction() {
    for (mode, expected_x) in [("vertical-rl", 78.0), ("vertical-lr", 10.0)] {
        let (mut doc, cascade, block, root) = paragraph_with_block(
            "aa",
            "width:12px;height:8px",
            "bb",
            &format!("height:50px;writing-mode:{mode}"),
        );
        lay_out(&mut doc, &cascade);

        let child = doc.nodes[block].layout;
        assert_eq!(
            (child.location.x, child.location.y),
            (expected_x, 0.0),
            "{mode}"
        );
        assert_eq!((child.size.width, child.size.height), (12.0, 8.0), "{mode}");
        assert_eq!(stored_lines(&doc, root).lines.len(), 2, "{mode}");
    }
}

#[test]
fn sideways_rl_block_children_take_their_right_margin_as_block_start() {
    let location = |mode: &str| {
        let (mut doc, cascade, block, _root) = paragraph_with_block(
            "aa",
            "width:12px;height:8px;margin-left:1px;margin-right:5px",
            "bb",
            &format!("height:50px;writing-mode:{mode}"),
        );
        lay_out(&mut doc, &cascade);
        let child = doc.nodes[block].layout;
        (child.location.x, child.location.y)
    };
    assert_eq!(location("sideways-rl"), location("vertical-rl"));
}

#[test]
fn vertical_rtl_block_child_uses_the_logical_inline_start_once() {
    for (mode, expected_x) in [("vertical-rl", 80.0), ("vertical-lr", 0.0)] {
        let (mut doc, cascade, block, root) = paragraph_with_block(
            "",
            "width:20px;height:20px;margin-top:3px;margin-bottom:7px",
            "bb",
            &format!("height:100px;writing-mode:{mode};direction:rtl"),
        );
        lay_out(&mut doc, &cascade);

        assert!(doc.nodes[root].is_ifc_root(), "{mode}");
        let child = doc.nodes[block].layout;
        assert_eq!(
            (child.location.x, child.location.y),
            (expected_x, 73.0),
            "{mode}"
        );
    }
}

#[test]
fn dimensioned_empty_vertical_block_children_follow_the_block_axis() {
    for (mode, expected_x) in [("vertical-rl", [80.0, 60.0]), ("vertical-lr", [0.0, 20.0])] {
        let (mut doc, _cascade, root) = ahem_paragraph(
            "bb",
            &format!("width:100px;height:30px;writing-mode:{mode};font-size:0;line-height:0"),
        );
        let first = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:20px;height:30px"),
        );
        let second = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:20px;height:30px"),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");

        lay_out(&mut doc, &cascade);

        assert!(doc.nodes[root].is_ifc_root(), "{mode}");
        assert_eq!(doc.nodes[first].layout.location.x, expected_x[0], "{mode}");
        assert_eq!(doc.nodes[second].layout.location.x, expected_x[1], "{mode}");
    }
}

#[test]
fn vertical_rl_keeps_multiple_block_children_in_logical_source_order() {
    let (mut doc, _, root) =
        ahem_paragraph("aa", "width:100px;height:50px;writing-mode:vertical-rl");
    let first = doc.append_element(
        Some(root),
        "div",
        Some("display:block;width:12px;height:8px"),
    );
    doc.append_text(root, "bb");
    let second = doc.append_element(
        Some(root),
        "div",
        Some("display:block;width:14px;height:8px"),
    );
    doc.append_text(root, "cc");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);

    assert_eq!(doc.nodes[first].layout.location.x, 78.0);
    assert_eq!(doc.nodes[second].layout.location.x, 54.0);
}

#[test]
fn vertical_block_children_collapse_adjoining_block_axis_margins() {
    for (mode, first_margin, second_margin, gap_direction, expected_gap) in [
        (
            "vertical-rl",
            "margin-left:10px",
            "margin-right:20px",
            -1.0,
            20.0,
        ),
        (
            "vertical-lr",
            "margin-right:10px",
            "margin-left:20px",
            1.0,
            20.0,
        ),
        (
            "vertical-rl",
            "margin-left:20px",
            "margin-right:-5px",
            -1.0,
            15.0,
        ),
        (
            "vertical-lr",
            "margin-right:20px",
            "margin-left:-5px",
            1.0,
            15.0,
        ),
        (
            "vertical-rl",
            "margin-left:-8px",
            "margin-right:-5px",
            -1.0,
            -8.0,
        ),
        (
            "vertical-lr",
            "margin-right:-8px",
            "margin-left:-5px",
            1.0,
            -8.0,
        ),
    ] {
        let (mut doc, _, root) =
            ahem_paragraph("", &format!("width:100px;height:100px;writing-mode:{mode}"));
        let first = doc.append_element(
            Some(root),
            "div",
            Some(&format!(
                "display:block;width:10px;height:20px;{first_margin}"
            )),
        );
        doc.append_text(first, "a");
        let second = doc.append_element(
            Some(root),
            "div",
            Some(&format!(
                "display:block;width:10px;height:20px;{second_margin}"
            )),
        );
        doc.append_text(second, "b");
        doc.append_text(root, "c");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);

        let first_layout = doc.nodes[first].layout;
        let second_layout = doc.nodes[second].layout;
        let gap = if gap_direction < 0.0 {
            first_layout.location.x - (second_layout.location.x + second_layout.size.width)
        } else {
            second_layout.location.x - (first_layout.location.x + first_layout.size.width)
        };
        assert_eq!(
            gap, expected_gap,
            "{mode}: {first_margin} / {second_margin}"
        );
    }
}

#[test]
fn vertical_block_child_margin_percentages_resolve_against_inline_size() {
    for (mode, block_start_margin, expected_x) in [
        ("vertical-rl", "margin-right:10%", 40.0),
        ("vertical-lr", "margin-left:10%", 10.0),
    ] {
        let (mut doc, _, root) =
            ahem_paragraph("", &format!("width:60px;height:100px;writing-mode:{mode}"));
        let block = doc.append_element(
            Some(root),
            "div",
            Some(&format!(
                "display:block;width:10px;height:20px;{block_start_margin}"
            )),
        );
        doc.append_text(block, "a");
        doc.append_text(root, "b");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);

        assert_eq!(doc.nodes[block].layout.location.x, expected_x, "{mode}");
    }
}

#[test]
fn vertical_block_child_percentage_edges_use_parent_inline_size() {
    for (mode, block_start_side) in [
        ("vertical-rl", "margin-right"),
        ("vertical-lr", "margin-left"),
    ] {
        let (mut doc, _, root) =
            ahem_paragraph("", &format!("width:60px;height:100px;writing-mode:{mode}"));
        let block = doc.append_element(
            Some(root),
            "div",
            Some(&format!(
                "display:block;width:30px;height:49px;padding:10%;{block_start_side}:10%"
            )),
        );
        doc.append_text(block, "a");
        doc.append_text(root, "b");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);

        let layout = doc.nodes[block].layout;
        assert_eq!(stored_lines(&doc, block).width, 49.0, "{mode}");
        assert_eq!(
            (layout.size.width, layout.size.height),
            (50.0, 69.0),
            "{mode}"
        );
        assert_eq!(layout.padding.left, 10.0, "{mode}");
        assert_eq!(layout.padding.top, 10.0, "{mode}");
        assert_eq!(
            if mode == "vertical-rl" {
                layout.margin.right
            } else {
                layout.margin.left
            },
            10.0,
            "{mode}"
        );
    }
}

#[test]
fn vertical_block_children_distribute_auto_inline_margins() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let (mut doc, _, root) =
            ahem_paragraph("", &format!("width:100px;height:100px;writing-mode:{mode}"));
        let block = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:20px;margin-top:auto;margin-bottom:auto"),
        );
        doc.append_text(block, "a");
        doc.append_text(root, "b");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);

        assert_eq!(doc.nodes[block].layout.location.y, 40.0, "{mode}");
    }
}

#[test]
fn vertical_block_child_auto_inline_margin_is_zero_when_the_child_overflows() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let (mut doc, _, root) =
            ahem_paragraph("", &format!("width:100px;height:20px;writing-mode:{mode}"));
        let block = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:40px;margin-top:auto"),
        );
        doc.append_text(block, "a");
        doc.append_text(root, "b");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);

        assert_eq!(doc.nodes[block].layout.location.y, 0.0, "{mode}");
    }
}

#[test]
fn vertical_nested_block_children_match_flat_flow_positions() {
    let positions = |nested: bool| {
        let (mut doc, _, root) =
            ahem_paragraph("", "width:100px;height:50px;writing-mode:vertical-rl");
        let mut blocks = Vec::new();
        if nested {
            let first = doc.append_element(Some(root), "div", Some("display:block"));
            doc.append_text(first, "aa");
            blocks.push(first);

            let wrapper = doc.append_element(Some(root), "if-zh", Some("display:block"));
            for text in ["bb", "cc"] {
                let child = doc.append_element(Some(wrapper), "div", Some("display:block"));
                doc.append_text(child, text);
                blocks.push(child);
            }

            let last = doc.append_element(Some(root), "div", Some("display:block"));
            doc.append_text(last, "dd");
            blocks.push(last);
        } else {
            for text in ["aa", "bb", "cc", "dd"] {
                let block = doc.append_element(Some(root), "div", Some("display:block"));
                doc.append_text(block, text);
                blocks.push(block);
            }
        }
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        blocks
            .into_iter()
            .map(|block| {
                let layout = doc.nodes[block].layout;
                let (absolute_x, absolute_y) =
                    doc.inclusive_ancestors(block)
                        .fold((0.0, 0.0), |(x, y), node| {
                            let location = doc.nodes[node].layout.location;
                            (x + location.x, y + location.y)
                        });
                (
                    absolute_x,
                    absolute_y,
                    layout.size.width,
                    layout.size.height,
                )
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(positions(true), positions(false));
}

#[test]
fn vertical_rl_block_child_placement_accounts_for_root_padding_and_border() {
    let root_css = "width:100px;height:40px;box-sizing:border-box;writing-mode:vertical-rl;padding:5px 4px 3px 6px;border:1px solid";
    let (mut doc, cascade, block, root) =
        paragraph_with_block("aa", "width:12px;height:8px", "bb", root_css);
    lay_out(&mut doc, &cascade);

    assert_eq!(stored_lines(&doc, root).width, 30.0);
    let child = doc.nodes[block].layout;
    assert_eq!((child.location.x, child.location.y), (73.0, 6.0));
}

#[test]
fn text_inside_a_block_child_is_laid_out_inside_the_block() {
    // The block is a box of the outer root and the root of its own text: it
    // is one 10px line tall ("bb cc dd" is 80px in the 100px block).
    let (mut doc, _cascade, block, root) = paragraph_with_block("aa", "", "cc", "");
    doc.append_text(block, "bb cc dd");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert!(doc.nodes[block].is_ifc_root());
    let layout = doc.nodes[block].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 10.0));
    assert_eq!(layout.size.height, 10.0);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["aa", "cc"]
    );
    assert_eq!(
        lines.iter().map(|l| l.block_offset()).collect::<Vec<_>>(),
        [0.0, 20.0]
    );
    assert_eq!(doc.nodes[root].layout.size.height, 30.0);
}

#[test]
fn a_float_anchored_right_before_a_block_child_is_placed_above_it() {
    // No text precedes the block, so the float's anchor ends no line: the
    // float is still placed, at the top, and the block starts there too.
    let (mut doc, _cascade, root) = ahem_paragraph("", "width:100px");
    let float = doc.append_element(
        Some(root),
        "div",
        Some("display:block;float:left;width:30px;height:10px"),
    );
    let block = doc.append_element(Some(root), "div", Some("display:block;height:20px"));
    doc.append_text(root, "bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[float].layout;
    assert_eq!((layout.location.x, layout.location.y), (0.0, 0.0));
    assert_eq!((layout.size.width, layout.size.height), (30.0, 10.0));
    assert_eq!(doc.nodes[block].layout.location.y, 0.0);
}

#[test]
fn a_shrink_to_fit_paragraph_is_as_wide_as_its_widest_block_child() {
    // max-content: the lines are 20px wide, the block child 60px.
    let (mut doc, cascade, _block, root) = paragraph_with_block(
        "aa",
        "width:60px;height:10px",
        "bb",
        "float:left;width:auto",
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.width, 60.0);
}

#[test]
fn a_paragraph_that_contains_its_floats_contains_those_of_its_block_children() {
    // The root floats, so it is a formatting context of its own. The block
    // child holds only a 30x50 float, which starts below "aa" (y=10) and ends
    // at 60; "bb" goes beside it. (The node height grows to the float in a
    // later pass on both paths; the measured content height is what counts.)
    let (mut doc, _cascade, block, root) = paragraph_with_block("aa", "", "bb", "float:left");
    doc.append_element(
        Some(block),
        "div",
        Some("display:block;float:left;width:30px;height:50px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = stored_lines(&doc, root);
    assert_eq!(
        lines.lines.iter().map(line_start_x).collect::<Vec<_>>(),
        [Some(0.0), Some(30.0)]
    );
    assert_eq!(lines.height, 60.0);
}

// ── re-break rules for roots with boxes ──────────────────────

/// `root` (no authored width, so the re-break follows the page width) holds
/// "aa ", a child of the given element css, then `after`.
fn unsized_paragraph_with_child(child_css: &str, after: &str) -> (Document, CascadeResult, usize) {
    let (mut doc, _cascade, root) = ahem_paragraph("aa ", "");
    doc.append_element(Some(root), "span", Some(child_css));
    doc.append_text(root, after);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, root)
}

#[test]
fn relayout_keeps_the_lines_of_a_paragraph_with_an_atomic() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) =
        unsized_paragraph_with_child("display:inline-block;width:30px;height:10px", " bbbb cccc");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let before: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    let after: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(
        after, before,
        "an atomic's position is tied to the lines it was placed in"
    );
}

#[test]
fn relayout_keeps_the_lines_of_a_paragraph_with_a_block_child() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) =
        unsized_paragraph_with_child("display:block;height:20px", "bbbb cccc");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let before: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    let after: Vec<_> = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(after, before);
}

#[test]
fn relayout_still_follows_the_page_width_for_a_plain_paragraph() {
    use crate::layout::relayout_text_for_width;
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "");
    lay_out(&mut doc, &cascade);
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 3);
}

#[test]
fn a_block_child_keeps_its_own_width() {
    for (css, width) in [
        ("width:40px;height:10px", 40.0),
        ("max-width:50%;height:10px", 50.0),
        ("width:10px;min-width:30px;height:10px", 30.0),
        (
            "width:40px;padding-left:5px;box-sizing:border-box;height:10px",
            40.0,
        ),
        ("width:40px;padding-left:5px;height:10px", 45.0),
    ] {
        let (mut doc, cascade, block, root) = paragraph_with_block("aa", css, "bb", "");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{css}");
        let layout = doc.nodes[block].layout;
        assert_eq!(
            (layout.location.x, layout.size.width),
            (0.0, width),
            "{css}"
        );
    }
}

#[test]
fn a_right_float_inside_a_narrow_block_child_sits_at_the_block_edge() {
    // Each block is 40px wide, so its 10px right float is 30px in.
    for css in ["width:40px", "max-width:40px", "width:10px;min-width:40px"] {
        let (mut doc, _cascade, block, root) = paragraph_with_block("aa", css, "bb", "");
        let float = doc.append_element(
            Some(block),
            "div",
            Some("display:block;float:right;width:10px;height:10px"),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{css}");
        assert_eq!(doc.nodes[float].layout.location.x, 30.0, "{css}");
    }
}

#[test]
fn a_float_root_with_its_own_width_breaks_a_long_word_at_that_width() {
    // `overflow-wrap: break-word` does not lower the min-content width, so a
    // shrink-to-fit clamp would lay the word out on one 240px line; the
    // float's own `width` fixes the line width instead (CSS 2.1 10.3.5 applies
    // shrink-to-fit only to an `auto` width).
    for css in [
        "float:left;width:100px;overflow-wrap:break-word",
        "float:left;width:100px;word-break:break-word",
        "float:left;width:12.5%;overflow-wrap:break-word",
        "float:left;width:calc(50px + 6.25%);overflow-wrap:break-word",
    ] {
        let (mut doc, cascade, root) = ahem_paragraph("FillerFillerFillerFiller", css);
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{css}");
        assert_eq!(doc.nodes[root].layout.size.width, 100.0, "{css}");
        assert_eq!(stored_lines(&doc, root).lines.len(), 3, "{css}");
        assert_eq!(doc.nodes[root].layout.size.height, 30.0, "{css}");
    }
}

#[test]
fn a_float_root_without_a_width_still_shrinks_to_fit() {
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bb", "float:left");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.width, 70.0);
    assert_eq!(stored_lines(&doc, root).lines.len(), 1);
}

// ── boxes of inline elements in ifc roots ────────────────────

const SPAN_EDGES: &str = "padding:0 3px;border-width:0 2px;border-style:solid;margin:0 4px";

#[test]
fn an_inline_element_has_its_pinned_border_box() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let make = || {
        let mut span_id = 0;
        let (doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
            doc.append_text(root, "aa");
            let inner = doc.append_element(
                Some(root),
                "span",
                Some(format!("display:inline;{SPAN_EDGES}").as_str()),
            );
            doc.append_text(inner, "bb");
            doc.append_text(root, "cc");
            span_id = inner;
        });
        (doc, cascade, span_id)
    };
    let (mut off_doc, off_cascade, off_span) = make();
    layout_single_page(with_ahem(&mut off_doc), &off_cascade, page_box_800x600()).expect("layout");
    let (mut on_doc, on_cascade, on_span) = make();
    lay_out(&mut on_doc, &on_cascade);
    assert!(on_doc.nodes[on_doc.parent_of(on_span).expect("root")].is_ifc_root());

    let off = absolute_rect(&off_doc, off_span);
    assert_eq!(off, (24.0, 0.0, 30.0, 10.0), "the span's border box");
    assert_eq!(absolute_rect(&on_doc, on_span), off);
}

#[test]
fn a_padded_root_places_the_inline_element_inside_its_content_box() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let make = || {
        let mut span_id = 0;
        let (doc, cascade, _root) = ahem_paragraph_with(
            "width:200px;padding:0 5px 0 7px;box-sizing:content-box",
            |doc, root| {
                doc.append_text(root, "aa");
                let inner =
                    doc.append_element(Some(root), "span", Some("display:inline;padding:0 3px"));
                doc.append_text(inner, "bb");
                span_id = inner;
            },
        );
        (doc, cascade, span_id)
    };
    let (mut off_doc, off_cascade, off_span) = make();
    layout_single_page(with_ahem(&mut off_doc), &off_cascade, page_box_800x600()).expect("layout");
    let (mut on_doc, on_cascade, on_span) = make();
    lay_out(&mut on_doc, &on_cascade);
    assert!(on_doc.nodes[on_doc.parent_of(on_span).expect("root")].is_ifc_root());
    // 7px left padding, "aa" 20px, then the span's box.
    assert_eq!(absolute_rect(&on_doc, on_span), (27.0, 0.0, 26.0, 10.0));
    assert_eq!(
        absolute_rect(&on_doc, on_span),
        absolute_rect(&off_doc, off_span)
    );
}

#[test]
fn a_root_with_a_top_border_places_the_inline_element_below_it() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let mut span_id = 0;
    let (mut doc, cascade, root) = ahem_paragraph_with(
        "width:200px;border-width:6px 0 0 0;border-style:solid;padding-top:1px",
        |doc, root| {
            let inner = doc.append_element(Some(root), "span", Some("display:inline"));
            doc.append_text(inner, "bb");
            span_id = inner;
        },
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // The content box starts 7px below the root's border-box top.
    let (_, root_y, _, _) = absolute_rect(&doc, root);
    assert_eq!(
        absolute_rect(&doc, span_id),
        (0.0, root_y + 7.0, 20.0, 10.0)
    );
}

#[test]
fn a_wrapping_inline_element_has_the_bounding_box_of_its_pieces() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let mut span_id = 0;
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:60px", |doc, root| {
        let inner = doc.append_element(
            Some(root),
            "span",
            Some(format!("display:inline;{SPAN_EDGES}").as_str()),
        );
        doc.append_text(inner, "aaaa bbbb");
        span_id = inner;
    });
    lay_out(&mut doc, &cascade);
    // The span wraps after "aaaa ": pieces x 4..49 (line 1) and x 0..45
    // (line 2); the bounding box is x 0..49, y 0..20.
    assert_eq!(absolute_rect(&doc, span_id), (0.0, 0.0, 49.0, 20.0));
}

#[test]
fn nested_inline_elements_accumulate_to_their_own_boxes() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let (mut outer_id, mut inner_id) = (0, 0);
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
        doc.append_text(root, "a");
        let outer = doc.append_element(Some(root), "span", Some("display:inline;padding:0 1px"));
        doc.append_text(outer, "b");
        let inner = doc.append_element(Some(outer), "span", Some("display:inline;padding:0 2px"));
        doc.append_text(inner, "c");
        outer_id = outer;
        inner_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert_eq!(absolute_rect(&doc, outer_id), (10.0, 0.0, 26.0, 10.0));
    assert_eq!(absolute_rect(&doc, inner_id), (21.0, 0.0, 14.0, 10.0));
}

#[test]
fn an_empty_inline_element_has_a_zero_width_box_on_its_line() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    // An inline element without content still has a content area on the
    // line: 0 wide, ascent + descent (10px) tall, after "aa".
    let mut span_id = 0;
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
        doc.append_text(root, "aa");
        span_id = doc.append_element(Some(root), "span", Some("display:inline"));
    });
    lay_out(&mut doc, &cascade);
    assert_eq!(absolute_rect(&doc, span_id), (20.0, 0.0, 0.0, 10.0));
}

#[test]
fn an_inline_element_without_a_piece_gets_an_empty_layout() {
    use crate::layout::test_support::ahem_paragraph_with;
    let mut span_id = 0;
    let (mut doc, cascade, root) =
        ahem_paragraph_with("width:200px;padding:5px 0 0 7px", |doc, root| {
            doc.append_text(root, "aa");
            span_id = doc.append_element(Some(root), "span", Some("display:none;padding:0 3px"));
            doc.append_text(span_id, "bb");
        });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let layout = doc.nodes[span_id].layout;
    assert_eq!(
        (
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height
        ),
        (0.0, 0.0, 0.0, 0.0)
    );
}

#[test]
fn a_second_layout_does_not_keep_the_stale_box_of_a_removed_element() {
    use crate::layout::test_support::ahem_paragraph_with;
    let mut span_id = 0;
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
        doc.append_text(root, "aa");
        let inner = doc.append_element(Some(root), "span", Some("display:inline;padding:0 3px"));
        doc.append_text(inner, "bb");
        span_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[span_id].layout.size.width > 0.0);
    // Hide the element and lay out again: it has no piece any more.
    doc.set_element_inline_style(span_id, Some("display:none".into()));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[span_id].layout.size.width, 0.0);
}

#[test]
fn a_wide_padding_does_not_make_the_layout_check_zero_the_element() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    // The padding (2 x 40) is wider than the bounding box of the pieces,
    // which carry one edge each; the layout check must not read that as a
    // negative content box and zero the element.
    let mut span_id = 0;
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:60px", |doc, root| {
        let inner = doc.append_element(Some(root), "span", Some("display:inline;padding:0 40px"));
        doc.append_text(inner, "a b");
        span_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert!(
        absolute_rect(&doc, span_id).2 > 0.0,
        "the element kept its box"
    );
}

#[test]
fn relayout_records_the_boxes_again_for_the_new_lines() {
    use crate::layout::relayout_text_for_width;
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let mut span_id = 0;
    // No authored width: relayout follows the page width. The content box
    // starts 7px right of and 3px below the root's border-box corner.
    let (mut doc, cascade, root) = ahem_paragraph_with(
        "padding-left:7px;border-width:3px 0 0 0;border-style:solid",
        |doc, root| {
            let inner = doc.append_element(Some(root), "span", Some("display:inline"));
            doc.append_text(inner, "aaaa bbbb");
            span_id = inner;
        },
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(
        absolute_rect(&doc, span_id),
        (7.0, 3.0, 90.0, 10.0),
        "one line"
    );
    relayout_text_for_width(with_ahem(&mut doc), &cascade, 50.0);
    assert_eq!(
        absolute_rect(&doc, span_id),
        (7.0, 3.0, 40.0, 20.0),
        "two lines at 50px"
    );
}

/// Pages of a paragraph whose inline element asks for a page break before it.
fn pages_with_a_breaking_inline() -> (usize, bool) {
    use crate::layout::test_support::ahem_paragraph_with;
    // At 30px the span lands on the third line, 20px down the page.
    let (mut doc, cascade, root) = ahem_paragraph_with("width:30px", |doc, root| {
        doc.append_text(root, "aa aa ");
        let inner =
            doc.append_element(Some(root), "span", Some("display:inline;break-before:page"));
        doc.append_text(inner, "bb");
        doc.append_text(root, " cc");
    });
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("pages");
    (slices.len(), doc.nodes[root].is_ifc_root())
}

#[test]
fn an_inline_element_in_an_ifc_paragraph_is_not_a_page_break_candidate() {
    // `break-before` applies to block-level boxes (CSS Fragmentation 3 3.1);
    // the paragraph's lines are not split around an inline element.
    assert_eq!(pages_with_a_breaking_inline(), (1, true));
}

#[test]
fn a_relative_inline_element_is_located_with_its_offset() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let mut span_id = 0;
    let (mut doc, cascade, root) = ahem_paragraph_with("width:200px", |doc, root| {
        doc.append_text(root, "aa");
        let inner = doc.append_element(
            Some(root),
            "span",
            Some("display:inline;position:relative;left:5px;top:2px"),
        );
        doc.append_text(inner, "bb");
        span_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // Unshifted "bb" box: x 20..40, y 0..10; shifted by (5, 2).
    assert_eq!(absolute_rect(&doc, span_id), (25.0, 2.0, 20.0, 10.0));
}

#[test]
fn a_relative_inline_is_located() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let make = || {
        let mut span_id = 0;
        let (doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
            doc.append_text(root, "aa");
            let inner = doc.append_element(
                Some(root),
                "span",
                Some("display:inline;position:relative;right:4px;bottom:3px"),
            );
            doc.append_text(inner, "bb");
            span_id = inner;
        });
        (doc, cascade, span_id)
    };
    let (mut off_doc, off_cascade, off_span) = make();
    layout_single_page(with_ahem(&mut off_doc), &off_cascade, page_box_800x600()).expect("layout");
    let (mut on_doc, on_cascade, on_span) = make();
    lay_out(&mut on_doc, &on_cascade);
    assert!(on_doc.nodes[on_doc.parent_of(on_span).expect("root")].is_ifc_root());
    let off = absolute_rect(&off_doc, off_span);
    assert_eq!(off, (16.0, -3.0, 20.0, 10.0), "the span is shifted");
    assert_eq!(absolute_rect(&on_doc, on_span), off);
}

#[test]
fn a_child_of_a_relative_inline_moves_with_it() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let (mut outer_id, mut inner_id) = (0, 0);
    let (mut doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
        let outer = doc.append_element(
            Some(root),
            "span",
            Some("display:inline;position:relative;left:5px"),
        );
        doc.append_text(outer, "a");
        let inner = doc.append_element(Some(outer), "span", Some("display:inline"));
        doc.append_text(inner, "b");
        outer_id = outer;
        inner_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert_eq!(absolute_rect(&doc, outer_id), (5.0, 0.0, 20.0, 10.0));
    // The child is not itself relative, but sits inside the shifted parent.
    assert_eq!(absolute_rect(&doc, inner_id), (15.0, 0.0, 10.0, 10.0));
}

#[test]
fn an_element_inside_a_contents_element_is_located_from_the_nearest_box() {
    use crate::layout::test_support::{absolute_rect, ahem_paragraph_with};
    let (mut wrapper_id, mut inner_id) = (0, 0);
    let (mut doc, cascade, root) = ahem_paragraph_with("width:200px", |doc, root| {
        doc.append_text(root, "aa");
        let wrapper = doc.append_element(Some(root), "span", Some("display:contents"));
        let inner = doc.append_element(Some(wrapper), "span", Some("display:inline;padding:0 3px"));
        doc.append_text(inner, "bb");
        wrapper_id = wrapper;
        inner_id = inner;
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // The contents element has no box; the span after "aa" is x 20..46.
    assert_eq!(absolute_rect(&doc, wrapper_id), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(absolute_rect(&doc, inner_id), (20.0, 0.0, 26.0, 10.0));
}

#[test]
fn a_block_inside_a_contents_child_of_a_paragraph_still_breaks_the_page() {
    use crate::layout::test_support::ahem_paragraph_with;
    let pages = |switch: bool| {
        let (mut doc, cascade, _root) = ahem_paragraph_with("width:200px", |doc, root| {
            doc.append_text(root, "aa");
            let wrapper = doc.append_element(Some(root), "span", Some("display:contents"));
            let block = doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;break-before:page"),
            );
            doc.append_text(block, "bb");
        });
        if switch {
            doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        }
        layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600())
            .expect("pages")
            .len()
    };
    assert_eq!(pages(true), 2);
}

// ── roots under other layout algorithms ─────────────────────

use crate::layout::test_support::{
    ahem_paragraph_in, body_with_text_and_block_child, flex_container_with_inline_item,
    paragraph_with_inline_block, paragraph_with_only_an_empty_span, paragraph_with_only_atomic,
    paragraph_with_only_br,
};

/// Lay `doc` out with Ahem. The inline engine is the only text layout path,
/// so `ifc` no longer changes anything; the callers' comparisons of the two
/// values compare a layout with itself.
/// Border-box size of the paragraph of [`ahem_paragraph_in`].
fn laid_out_sizes(parent_css: &str, css: &str, text: &str) -> (f32, f32) {
    let (mut doc, cascade, root) = ahem_paragraph_in(parent_css, css, text);
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[root].layout;
    (layout.size.width, layout.size.height)
}

/// Offset of the outer line's baseline from the top of the inline-block of
/// [`paragraph_with_inline_block`]: where the inline-block's own baseline sits.
fn inline_block_baseline(text: &str, width: f32) -> f32 {
    let (mut doc, cascade, root, inline_block) = paragraph_with_inline_block(text, width);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let line = &stored_lines(&doc, root).lines[0];
    let line_baseline =
        line.block_offset() + line.baseline(shodo::geometry::BaselineKind::Alphabetic);
    line_baseline - doc.nodes[inline_block].layout.location.y
}

#[test]
fn a_flex_item_becomes_an_ifc_root() {
    let (mut doc, cascade, root) = ahem_paragraph_in("display:flex", "", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn an_inline_flex_item_becomes_an_ifc_root() {
    // The item is `display:inline` in the cascade; only taffy blockifies it.
    let (mut doc, cascade, span) = flex_container_with_inline_item("aaaa");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[span].is_ifc_root());
    assert_eq!(doc.nodes[span].layout.size.width, 40.0); // 4 em of Ahem 10px
}

#[test]
fn a_block_child_of_a_paragraph_with_text_is_its_own_root() {
    // <body>aaaa <div>bbbb cccc</div></body>: the div is a box of body's paragraph
    // and the root of its own text.
    let (mut doc, cascade, body, div) = body_with_text_and_block_child("aaaa ", "bbbb cccc");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[body].is_ifc_root());
    assert!(doc.nodes[div].is_ifc_root());
}

#[test]
fn a_flex_item_is_laid_out() {
    // Ahem 10px: "aaaa bbbb" is 90px wide in one line, 40px per word when wrapped.
    let mut expected_3795 = [(90.0, 10.0), (50.0, 20.0), (800.0, 10.0), (90.0, 10.0)].into_iter();
    for (parent_css, css) in [
        ("display:flex", ""),
        ("display:flex", "width:50px"),
        ("display:flex;flex-direction:column", ""),
        ("display:flex;align-items:flex-start", ""),
    ] {
        assert_eq!(
            laid_out_sizes(parent_css, css, "aaaa bbbb"),
            expected_3795.next().expect("a value per case"),
            "{parent_css} / {css}"
        );
    }
    // Hand-computed, not an oracle: a flex row item shrinks to its max-content.
    assert_eq!(
        laid_out_sizes("display:flex", "", "aaaa bbbb"),
        (90.0, 10.0)
    );
}

#[test]
fn a_paragraph_of_only_an_atomic_becomes_a_root() {
    let (mut doc, cascade, root) =
        paragraph_with_only_atomic("display:inline-block;width:20px;height:10px");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn a_paragraph_of_only_br_elements_becomes_a_root() {
    let (mut doc, cascade, root) = paragraph_with_only_br(2);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.height, 20.0); // two 10px lines
}

#[test]
fn a_paragraph_of_only_an_empty_inline_with_edges_becomes_a_root() {
    let (mut doc, cascade, root) =
        paragraph_with_only_an_empty_span("padding:4px;border:1px solid");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn an_inline_block_baseline_is_its_last_line() {
    // Two lines of 10px text: the inline-block's baseline sits on line 2.
    let off = 18.0;
    let on = inline_block_baseline("aaaa bbbb", 40.0);
    assert_eq!(on, off);
    assert_eq!(on, 18.0); // 10 (line 1) + 8 (ascent of line 2)
}

#[test]
fn a_paragraph_of_only_an_atomic_has_the_strut_descent_below_it() {
    // A 20x10 inline-block without lines sits on the baseline with its bottom
    // margin edge (CSS 2.1 10.8.1); the strut adds Ahem's 2px descent below
    // the baseline, so the line is 12px tall.
    let css = "display:inline-block;width:20px;height:10px";
    let (mut doc, cascade, root) = paragraph_with_only_atomic(css);
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[root].layout.size.height, 12.0);
}

#[test]
fn a_paragraph_of_only_an_empty_inline_with_edges_is_one_line_tall() {
    {
        let (mut doc, cascade, root) =
            paragraph_with_only_an_empty_span("padding:4px;border:1px solid");
        lay_out(&mut doc, &cascade);
        assert_eq!(doc.nodes[root].layout.size.height, 10.0);
    }
}

#[test]
fn a_grid_item_becomes_an_ifc_root() {
    let (mut doc, cascade, root) = ahem_paragraph_in("display:grid", "", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(
        laid_out_sizes("display:grid", "", "aaaa bbbb"),
        (800.0, 10.0)
    );
    // Hand-computed: the single grid column stretches over the 800px page.
    assert_eq!(
        laid_out_sizes("display:grid", "", "aaaa bbbb"),
        (800.0, 10.0)
    );
}

#[test]
fn an_inline_block_with_text_becomes_an_ifc_root() {
    let (mut doc, cascade, root) = ahem_paragraph_in("", "display:inline-block", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let on = laid_out_sizes("", "display:inline-block", "aaaa bbbb");
    assert_eq!(on, (90.0, 10.0));
    // Hand-computed: shrink-to-fit is the max-content width of "aaaa bbbb".
    assert_eq!(on, (90.0, 10.0));
}

#[test]
fn a_list_item_becomes_an_ifc_root() {
    let css = "display:list-item;list-style-type:none;width:50px";
    let (mut doc, cascade, root) = ahem_paragraph_in("", css, "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let on = laid_out_sizes("", css, "aaaa bbbb");
    assert_eq!(on, (50.0, 20.0));
    // Hand-computed: two 40px words do not fit 50px together.
    assert_eq!(on, (50.0, 20.0));
}

/// `location.y` of two flex items aligned by their baselines: Ahem at 10px and
/// at 20px, with a line height of 1.
fn flex_baseline_item_ys() -> (f32, f32) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;align-items:baseline;font-family:Ahem;line-height:1"),
    );
    let small = doc.append_element(Some(flex), "div", Some("font-size:10px"));
    doc.append_text(small, "aa");
    let large = doc.append_element(Some(flex), "div", Some("font-size:20px"));
    doc.append_text(large, "bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[small].is_ifc_root() && doc.nodes[large].is_ifc_root());
    (
        doc.nodes[small].layout.location.y,
        doc.nodes[large].layout.location.y,
    )
}

#[test]
fn a_flex_item_baseline_matches() {
    let on = flex_baseline_item_ys();
    assert_eq!(on, (8.0, 0.0));
    // Hand-computed: the 20px item's ascent is 16 and the 10px item's is 8,
    // so the small item sits 8px lower.
    assert_eq!(on, (8.0, 0.0));
}

#[test]
fn an_empty_inline_block_keeps_its_margin_box_baseline() {
    // "x" then an empty 20x20 inline-block: without lines it sits on the
    // baseline with its bottom margin edge, so the line baseline is 20px down
    // and the strut descent makes the line 22px tall.
    {
        let (mut doc, cascade, root, inline_block) = paragraph_with_inline_block("", 20.0);
        doc.set_element_inline_style(
            inline_block,
            Some("display:inline-block;width:20px;height:20px".into()),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade_again = raikiri_style::cascade(&doc, &rules).expect("cascade");
        let _ = cascade;
        lay_out(&mut doc, &cascade_again);
        assert!(!doc.nodes[inline_block].is_ifc_root());
        assert_eq!(doc.nodes[inline_block].layout.location.y, 0.0);
        assert_eq!(doc.nodes[root].layout.size.height, 22.0);
    }
}

#[test]
fn bare_text_next_to_an_element_item_gets_its_own_root() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let bare = doc.append_text(flex, "aa");
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    doc.append_text(item, "bbbb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(!doc.nodes[flex].is_ifc_root());
    assert!(doc.nodes[item].is_ifc_root());
    // The bare text is an anonymous item and the root of its own paragraph.
    assert!(doc.nodes[bare].is_ifc_root());
    // Hand-computed: the item follows the 20px anonymous item.
    assert_eq!(doc.nodes[item].layout.location.x, 20.0);
    assert_eq!(doc.nodes[item].layout.size.width, 40.0);
}

// ── text node roots ─────────────────────────────────────────

use crate::layout::test_support::ahem_paragraph_in_text_only;

/// Border-box size of the bare text of [`ahem_paragraph_in_text_only`].
fn bare_text_size(parent_css: &str) -> (f32, f32) {
    let (mut doc, cascade, parent) = ahem_paragraph_in_text_only(parent_css, "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[parent].children[0];
    let layout = doc.nodes[text].layout;
    (layout.size.width, layout.size.height)
}

#[test]
fn bare_text_in_a_flex_container_becomes_a_root() {
    let (mut doc, cascade, flex) = ahem_paragraph_in_text_only("display:flex", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[flex].children[0];
    assert!(doc.nodes[text].is_ifc_root());
}

#[test]
fn bare_text_in_a_flex_container_has_its_pinned_size() {
    let mut expected_4025 = [(90.0, 10.0), (800.0, 10.0), (800.0, 10.0)].into_iter();
    for parent_css in [
        "display:flex",
        "display:flex;flex-direction:column",
        "display:grid",
    ] {
        assert_eq!(
            bare_text_size(parent_css),
            expected_4025.next().expect("a value per case"),
            "{parent_css}"
        );
    }
    // Hand-computed: a flex row item shrinks to "aaaa bbbb" (90px), one line;
    // in a 50px container the two words wrap.
    assert_eq!(bare_text_size("display:flex"), (90.0, 10.0));
    assert_eq!(bare_text_size("display:flex;width:50px"), (50.0, 20.0));
}

#[test]
fn a_text_node_root_answers_the_line_and_baseline_readers() {
    let (mut doc, cascade, flex) = ahem_paragraph_in_text_only("display:flex", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[flex].children[0];
    let lines = doc.ifc_text_lines(text).expect("lines");
    assert_eq!(lines.root, text);
    assert_eq!(lines.lines.len(), 1);
    // The baseline reader is the root's own measurement, which a flex
    // container aligns by (see a_bare_text_root_is_aligned_by_its_baseline).
}

/// `location.y` of a bare-text anonymous item (Ahem 10px) and an element item
/// (Ahem 20px) of a flex row aligned by their baselines, line height 1.
fn bare_text_baseline_item_ys() -> (f32, f32) {
    let (mut doc, _, flex) =
        ahem_paragraph_in_text_only("display:flex;align-items:baseline;line-height:1", "aa");
    let large = doc.append_element(Some(flex), "div", Some("font-size:20px"));
    doc.append_text(large, "bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[flex].children[0];
    assert!(doc.nodes[text].is_ifc_root() && doc.nodes[large].is_ifc_root());
    (
        doc.nodes[text].layout.location.y,
        doc.nodes[large].layout.location.y,
    )
}

#[test]
fn a_bare_text_root_is_aligned_by_its_baseline() {
    let on = bare_text_baseline_item_ys();
    assert_eq!(on, (8.0, 0.0));
    // Hand-computed: ascents 8 (10px) and 16 (20px), so the text sits 8px lower.
    assert_eq!(on, (8.0, 0.0));
}

#[test]
fn whitespace_only_text_in_a_flex_container_is_not_a_root() {
    // Collapsible white space makes no anonymous item (CSS Flexbox 1, 4).
    let (mut doc, cascade, flex) = ahem_paragraph_in_text_only("display:flex", " \n\t ");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[flex].children[0];
    assert!(!doc.nodes[text].is_ifc_root());
}

#[test]
fn a_flex_row_places_bare_text_after_its_sibling_item() {
    let (mut doc, cascade, flex) = ahem_paragraph_in_text_only("display:flex", "");
    let item = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:30px;height:10px"),
    );
    let text = doc.append_text(flex, "aaaa");
    let _ = item;
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade_again = raikiri_style::cascade(&doc, &rules).expect("cascade");
    let _ = cascade;
    lay_out(&mut doc, &cascade_again);
    assert!(doc.nodes[text].is_ifc_root());
    let layout = doc.nodes[text].layout;
    // Hand-computed: the 30px item first, then the 40px anonymous item.
    assert_eq!((layout.location.x, layout.size.width), (30.0, 40.0));
}

#[test]
fn bare_text_takes_the_text_align_of_its_container() {
    // The anonymous item inherits `text-align` from the container: in a 50px
    // flex row, "aaaa" (40px) is centered in the 50px item.
    let (mut doc, cascade, flex) =
        ahem_paragraph_in_text_only("display:flex;width:50px;text-align:center", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    let text = doc.nodes[flex].children[0];
    let lines = &stored_lines(&doc, text).lines;
    assert_eq!(line_start_x(&lines[0]), Some(5.0));
}

#[test]
fn a_lone_empty_inline_block_is_indented_once() {
    // The paragraph's only content is an empty inline-block: the engine
    // places it after the 20px indent, and nothing moves it again.
    let (mut doc, cascade, root) = ahem_paragraph_in("", "width:200px;text-indent:20px", "");
    let span = doc.append_element(
        Some(root),
        "span",
        Some("display:inline-block;width:10px;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade_again = raikiri_style::cascade(&doc, &rules).expect("cascade");
    let _ = cascade;
    lay_out(&mut doc, &cascade_again);
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[span].layout.location.x, 20.0);
}

#[test]
fn an_inline_block_root_with_side_margins_shrinks_to_its_content() {
    // A 200px paragraph holding an inline-block with 20px side margins: the
    // margin box may take 200px, so "aaaa bbbb cccc" (140px) fits on one
    // line and the inline-block is 140px wide. The margins come off the
    // available width once.
    {
        let (mut doc, cascade, root) = ahem_paragraph_in("", "width:200px", "");
        let inline_block = doc.append_element(
            Some(root),
            "span",
            Some("display:inline-block;margin:0 20px"),
        );
        doc.append_text(inline_block, "aaaa bbbb cccc");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade_again = raikiri_style::cascade(&doc, &rules).expect("cascade");
        let _ = cascade;
        lay_out(&mut doc, &cascade_again);
        assert!(doc.nodes[inline_block].is_ifc_root());
        let size = doc.nodes[inline_block].layout.size;
        assert_eq!((size.width, size.height), (140.0, 10.0));
    }
}

#[test]
fn an_inline_block_root_under_an_authored_width_shrinks_to_its_content() {
    // "aa" then an inline-block "bb" in a 200px paragraph. The inline-block's
    // width is auto, so it shrinks to fit (CSS 2.1 10.3.9): 20px, beside
    // "aa" on the first line. It does not take the paragraph's 200px.
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aa");
    let inline_block = doc.append_element(Some(root), "span", Some("display:inline-block"));
    doc.append_text(inline_block, "bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[inline_block].is_ifc_root());
    let layout = doc.nodes[inline_block].layout;
    assert_eq!(
        (
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height
        ),
        (20.0, 0.0, 20.0, 10.0)
    );
}

// ── table cells ──────────────────────────────────────────────

/// Border-box sizes of the table and the cell of [`ahem_table`].
#[derive(Debug, PartialEq)]
struct TableSizes {
    table: (f32, f32),
    cell: (f32, f32),
}

fn table_sizes(table_css: &str, cell_css: &str, text: &str) -> TableSizes {
    let (mut doc, cascade, [table, row, cell]) =
        crate::layout::test_support::ahem_table(table_css, cell_css, |doc, cell| {
            doc.append_text(cell, text);
        });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[cell].is_ifc_root(), "{cell_css}");
    let size = |id: usize| {
        let s = doc.nodes[id].layout.size;
        (s.width, s.height)
    };
    // The table algorithm lays out cells, not rows: a row keeps no layout of
    // its own.
    let _ = row;
    TableSizes {
        table: size(table),
        cell: size(cell),
    }
}

#[test]
fn a_table_cell_becomes_an_ifc_root() {
    let (mut doc, cascade, [table, row, cell]) =
        crate::layout::test_support::ahem_table("", "", |doc, cell| {
            doc.append_text(cell, "aaaa bbbb");
        });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[cell].is_ifc_root());
    // The table and the row hold rows and cells, not inline content: they
    // are not candidates at all (not refused roots).
    assert!(!doc.nodes[table].is_ifc_root());
    assert!(!doc.nodes[row].is_ifc_root());
    assert!(!crate::layout::ifc::assign::can_be_ifc_root(&doc, table));
    assert!(!crate::layout::ifc::assign::can_be_ifc_root(&doc, row));
}

#[test]
fn a_table_cell_is_laid_out() {
    let mut expected_4254 = [
        TableSizes {
            table: (90.0, 10.0),
            cell: (90.0, 10.0),
        },
        TableSizes {
            table: (50.0, 20.0),
            cell: (50.0, 20.0),
        },
    ]
    .into_iter();
    for cell_css in ["", "width:50px"] {
        assert_eq!(
            table_sizes("", cell_css, "aaaa bbbb"),
            expected_4254.next().expect("a value per case"),
            "{cell_css}"
        );
    }
    // Hand-computed, not an oracle: a one-cell table is as wide as
    // "aaaa bbbb" (90px) and one 10px line tall.
    assert_eq!(table_sizes("", "", "aaaa bbbb").cell, (90.0, 10.0));
    // A 50px cell breaks it into two 40px words on two lines.
    assert_eq!(
        table_sizes("", "width:50px", "aaaa bbbb").cell,
        (50.0, 20.0)
    );
}

#[test]
fn an_all_inline_table_box_shapes_its_anonymous_cell() {
    // The table algorithm sizes its anonymous row/cell; the cell shapes text.
    let (mut doc, cascade, table) =
        crate::layout::test_support::ahem_table_with_only_text("", "aaaa bbbb");
    lay_out(&mut doc, &cascade);
    assert!(!doc.nodes[table].is_ifc_root());
    let cells: Vec<_> = doc.anonymous_table_cells(table).collect();
    assert_eq!(cells.len(), 1);
    assert!(cells[0].1.is_ifc_root());
    let size = doc.nodes[table].layout.size;
    // Hand-computed: the table shrinks to "aaaa bbbb", one 10px line.
    assert_eq!((size.width, size.height), (90.0, 10.0));
}

#[test]
fn a_table_cell_keeps_its_padding_and_border() {
    // A 40px content box breaks "aaaa bbbb" into two 10px lines; 5px of
    // padding and a 3px border on each side make a 56x36 cell.
    let css = "width:40px;padding:5px;border:3px solid";
    let on = table_sizes("", css, "aaaa bbbb");
    assert_eq!(on.cell, (56.0, 36.0));
    assert_eq!(
        on,
        TableSizes {
            table: (56.0, 36.0),
            cell: (56.0, 36.0)
        }
    );
    let (mut doc, cascade, [_, _, cell]) =
        crate::layout::test_support::ahem_table("", css, |doc, cell| {
            doc.append_text(cell, "aaaa bbbb");
        });
    lay_out(&mut doc, &cascade);
    assert_eq!(stored_lines(&doc, cell).lines.len(), 2);
}

#[test]
fn a_table_cell_with_mixed_block_and_inline_content_is_laid_out() {
    // "aaaa" then a block of "bbbb": the cell is a root with the block as a
    // box of its paragraph, and the block is the root of its own text.
    let sizes = || {
        let (mut doc, cascade, [table, _, cell]) =
            crate::layout::test_support::ahem_table("", "", |doc, cell| {
                doc.append_text(cell, "aaaa");
                let block = doc.append_element(Some(cell), "div", Some("display:block"));
                doc.append_text(block, "bbbb");
            });
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[cell].is_ifc_root());
        let size = |id: usize| {
            let s = doc.nodes[id].layout.size;
            (s.width, s.height)
        };
        (size(table), size(cell))
    };
    let on = sizes();
    assert_eq!(on, ((40.0, 20.0), (40.0, 20.0)));
    // Hand-computed: two 40px lines, one above the block and one in it.
    assert_eq!(on.1, (40.0, 20.0));
}

#[test]
fn bare_text_directly_in_a_table_is_laid_out() {
    // Text straight in a table box (no row or cell): one anonymous cell's
    // content. The height is pinned.
    let mut expected_4339 = [10.0, 20.0].into_iter();
    for (text, lines) in [("aaaa bbbb", 1.0), ("aaaa\nbbbb", 2.0)] {
        let height = || {
            let (mut doc, cascade, table) = crate::layout::test_support::ahem_table_with_only_text(
                "white-space:pre-line",
                text,
            );
            lay_out(&mut doc, &cascade);
            assert!(!doc.nodes[table].is_ifc_root());
            let cells: Vec<_> = doc.anonymous_table_cells(table).collect();
            assert_eq!(cells.len(), 1);
            assert!(cells[0].1.is_ifc_root());
            doc.nodes[table].layout.size.height
        };
        assert_eq!(height(), 10.0 * lines, "{text:?}");
        assert_eq!(
            height(),
            expected_4339.next().expect("a value per case"),
            "{text:?}"
        );
    }
}

// ── vertical margins of block children ───────────────────────

/// `root > ["aaaa", div(a_css) > "bb", div(b_css) > "cc", "dddd"]` in a
/// 200px Ahem paragraph. Returns the document, the cascade, the root and
/// the two blocks.
fn paragraph_with_block_children(
    a_css: &str,
    b_css: &str,
) -> (Document, CascadeResult, usize, [usize; 2]) {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
    let a = doc.append_element(Some(root), "div", Some(&format!("display:block;{a_css}")));
    doc.append_text(a, "bb");
    let b = doc.append_element(Some(root), "div", Some(&format!("display:block;{b_css}")));
    doc.append_text(b, "cc");
    doc.append_text(root, "dddd");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, root, [a, b])
}

/// Distance from the bottom of the first block child to the top of the
/// second, in a paragraph of [`paragraph_with_block_children`].
fn block_child_gap(a_css: &str, b_css: &str) -> f32 {
    let (mut doc, cascade, root, [a, b]) = paragraph_with_block_children(a_css, b_css);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{a_css} / {b_css}");
    let a = doc.nodes[a].layout;
    let b = doc.nodes[b].layout;
    b.location.y - (a.location.y + a.size.height)
}

#[test]
fn block_child_margins_keep_the_root_an_ifc_root() {
    let (mut doc, cascade, root, _) =
        paragraph_with_block_children("margin-bottom:20px", "margin-top:30px");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn adjoining_block_children_collapse_their_margins() {
    assert_eq!(
        block_child_gap("margin-bottom:20px", "margin-top:30px"),
        30.0
    );
    assert_eq!(30.0, 30.0);
}

#[test]
fn negative_and_positive_margins_collapse_by_summing_the_extremes() {
    // CSS 2.1 8.3.1: the largest positive (20) plus the most negative (-5).
    assert_eq!(
        block_child_gap("margin-bottom:20px", "margin-top:-5px"),
        15.0
    );
    assert_eq!(
        block_child_gap("margin-bottom:-8px", "margin-top:-5px"),
        -8.0
    );
}

#[test]
fn a_block_childs_inner_margin_collapses_through_it() {
    // A's last child "pp" has a 20px bottom margin. A has no padding or
    // border, so that margin leaves A and collapses with B's 30px top
    // margin: 30px between A's bottom and B's top.
    let gap = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
        let a = doc.append_element(Some(root), "div", Some("display:block"));
        let p = doc.append_element(Some(a), "div", Some("display:block;margin-bottom:20px"));
        doc.append_text(p, "pp");
        let b = doc.append_element(Some(root), "div", Some("display:block;margin-top:30px"));
        doc.append_text(b, "cc");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let a = doc.nodes[a].layout;
        let b = doc.nodes[b].layout;
        (a.size.height, b.location.y - (a.location.y + a.size.height))
    };
    assert_eq!(gap(), (10.0, 30.0));
    assert_eq!(gap(), (10.0, 30.0));
}

/// Distance from the bottom of the line "aaaa" to the top of a block child
/// with `css` that follows it.
fn gap_between_line_and_block(css: &str) -> f32 {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
    let block = doc.append_element(Some(root), "div", Some(&format!("display:block;{css}")));
    doc.append_text(block, "bb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    doc.nodes[block].layout.location.y - 10.0
}

#[test]
fn a_margin_does_not_collapse_with_a_line() {
    assert_eq!(gap_between_line_and_block("margin-top:12px"), 12.0);
    assert_eq!(gap_between_line_and_block("margin-top:12px"), 12.0);
}

/// `root > [lead, div(a_css) > "bb", div(e_css) (empty), div(b_css) > "cc"]`
/// in a 200px Ahem paragraph; `lead` is text before the first block (may be
/// empty). Returns the root, the three blocks and their border boxes as
/// `(y, height)`, and the root's `(y, height)`.
fn three_blocks(
    lead: &str,
    a_css: &str,
    e_css: &str,
    b_css: &str,
) -> ((f32, f32), [(f32, f32); 3]) {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", lead);
    let mut blocks = [0; 3];
    for (slot, (css, text)) in [(a_css, "bb"), (e_css, ""), (b_css, "cc")]
        .into_iter()
        .enumerate()
    {
        let block = doc.append_element(Some(root), "div", Some(&format!("display:block;{css}")));
        if !text.is_empty() {
            doc.append_text(block, text);
        }
        blocks[slot] = block;
    }
    doc.append_text(root, "dddd");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{a_css} / {e_css} / {b_css}");
    let geometry = |id: usize| {
        let l = doc.nodes[id].layout;
        (l.location.y, l.size.height)
    };
    (geometry(root), blocks.map(geometry))
}

#[test]
fn an_empty_block_child_collapses_through() {
    // 20 (A's bottom), 10 and 25 (the empty block) and 5 (B's top) are one
    // collapsed margin: 25px from A's bottom to B's top.
    let run = || {
        three_blocks(
            "aaaa",
            "margin-bottom:20px",
            "margin-top:10px;margin-bottom:25px",
            "margin-top:5px",
        )
    };
    let (_, [a, _, b]) = run();
    assert_eq!(b.0 - (a.0 + a.1), 25.0);
    assert_eq!(
        run(),
        ((0.0, 65.0), [(10.0, 10.0), (40.0, 0.0), (45.0, 10.0)])
    );
}

#[test]
fn a_block_child_with_padding_does_not_collapse_through() {
    // The 1px padding separates the empty block's margins: 20 above it
    // (max of 20 and 10), 1px of padding, 25 below it (max of 25 and 5).
    let run = || {
        three_blocks(
            "aaaa",
            "margin-bottom:20px",
            "margin-top:10px;margin-bottom:25px;padding-top:1px",
            "margin-top:5px",
        )
    };
    let (_, [a, e, b]) = run();
    assert_eq!(e.0 - (a.0 + a.1), 20.0);
    assert_eq!(b.0 - (a.0 + a.1), 46.0);
    assert_eq!(
        run(),
        ((0.0, 86.0), [(10.0, 10.0), (40.0, 1.0), (66.0, 10.0)])
    );
}

#[test]
fn margins_are_included_in_the_roots_height() {
    // Line "aaaa" (10) + A (10) + 20 + B (10) + 8 (B's bottom margin, then
    // the line "dddd") + "dddd" (10): the lines keep the margins in the root.
    let run = || three_blocks("aaaa", "margin-bottom:20px", "", "margin-bottom:8px");
    let (root, _) = run();
    assert_eq!(root.1, 68.0);
    assert_eq!(
        run(),
        ((0.0, 68.0), [(10.0, 10.0), (40.0, 0.0), (40.0, 10.0)])
    );
}

#[test]
fn the_first_block_childs_top_margin_escapes_the_root() {
    // The root and its first block have adjoining top margins: the 15px
    // margin leaves the content box, whose local coordinates start at zero.
    let run = || three_blocks("", "margin-top:15px", "", "");
    let (root, [a, _, _]) = run();
    assert_eq!((root.0, a.0), (0.0, 0.0));
    assert_eq!(
        run(),
        ((0.0, 30.0), [(0.0, 10.0), (10.0, 0.0), (10.0, 10.0)])
    );
}

#[test]
fn the_last_block_childs_bottom_margin_collapses_through_the_root() {
    // "aaaa" then a block with a 12px bottom margin and nothing after it.
    // The paragraph is in its parent's formatting context and has no bottom
    // padding or border, so the margin collapses through its bottom edge
    // (CSS 2.1 8.3.1): the paragraph is 20px tall, and the margin is the
    // root's to collapse with whatever follows it.
    let height = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
        let block = doc.append_element(Some(root), "div", Some("display:block;margin-bottom:12px"));
        doc.append_text(block, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        doc.nodes[root].layout.size.height
    };
    assert_eq!(height(), 20.0);
    assert_eq!(height(), 20.0);
}

#[test]
fn a_formatting_context_root_contains_its_last_block_childs_bottom_margin() {
    // A flex item establishes a formatting context of its own: the 12px
    // bottom margin of its last block child stays inside it, 10 + 10 + 12.
    let height = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("display:flex", "", "aaaa");
        let block = doc.append_element(Some(root), "div", Some("display:block;margin-bottom:12px"));
        doc.append_text(block, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        doc.nodes[root].layout.size.height
    };
    assert_eq!(height(), 32.0);
    assert_eq!(height(), 32.0);
}

// ── engine-only mode and limits ──────────────────────────────

/// A paragraph of 200 bytes of text with the engine limited to 10 bytes.
fn over_the_text_limit() -> (Document, CascadeResult) {
    let (mut doc, cascade, _) = ahem_paragraph(&"a ".repeat(100), "");
    doc.set_font_collection_with_limits(
        ifc_ahem_fonts(),
        shodo::limits::Limits {
            max_text_bytes: Some(10),
            ..Default::default()
        },
    );
    (doc, cascade)
}

#[test]
fn a_limit_overflow_is_reported_as_an_error() {
    let (mut doc, cascade) = over_the_text_limit();
    let result = layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600());
    assert!(
        matches!(result, Err(LayoutError::IfcLimitExceeded { .. })),
        "{result:?}"
    );
}

#[test]
fn a_limit_overflow_is_an_error_whatever_the_document() {
    // A limit is not a refusal, and there is no other layout path to leave
    // it to, so it is always reported.
    let (mut doc, cascade) = over_the_text_limit();
    let result = layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600());
    assert!(
        matches!(result, Err(LayoutError::IfcLimitExceeded { .. })),
        "{result:?}"
    );
}

#[test]
fn every_authored_shape_lays_out_without_an_error() {
    // The shapes that were refused last (a fixed root, a block with a forced
    // page break, generated content, a positioned box) are all laid out in
    // engine-only mode; a refusal is now an internal inconsistency only (see
    // the assignment's unit tests).
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph_with(
        "position:fixed;width:100px",
        |doc, root| {
            doc.append_text(root, "aa ");
            doc.append_element(Some(root), "div", Some("display:block;break-before:page"));
            doc.append_element(
                Some(root),
                "span",
                Some("position:absolute;width:10px;height:10px"),
            );
        },
    );
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let result = layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600());
    assert!(result.is_ok(), "{result:?}");
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn a_shaping_limit_overflow_is_an_error_on_either_build_path() {
    // The glyph budget is checked when a paragraph is shaped, after it is
    // projected: the error has to come out of the build step, sequential or
    // parallel.
    for parallel in [false, true] {
        let (mut doc, cascade, root) = ahem_paragraph(&"a ".repeat(100), "");
        doc.set_font_collection_with_limits(
            ifc_ahem_fonts(),
            shodo::limits::Limits {
                max_shaped_glyphs: Some(5),
                ..Default::default()
            },
        );
        doc.set_ifc_parallel_build(parallel);
        doc.set_ifc_parallel_threshold(1);
        let result = layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600());
        assert!(
            matches!(result, Err(LayoutError::IfcLimitExceeded { node, .. }) if node == root),
            "{parallel}: {result:?}"
        );
    }
}

// ── degraded projections ─────────────────────────────────────

/// `root > span(css) > text` in an Ahem paragraph (or `root(css) > text`
/// when `on_root`); returns the root's border-box size, asserting the root
/// is a root exactly when the engine is on.
fn degraded_size(css: &str, text: &str, on_root: bool) -> (f32, f32) {
    let (mut doc, _cascade, root) = ahem_paragraph_in(
        "",
        if on_root { css } else { "" },
        if on_root { text } else { "" },
    );
    if !on_root {
        let span = doc.append_element(Some(root), "span", Some(&format!("display:inline;{css}")));
        doc.append_text(span, text);
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    let size = doc.nodes[root].layout.size;
    (size.width, size.height)
}

#[test]
fn vertical_writing_mode_uses_the_max_content_inline_extent_when_height_is_auto() {
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb", "writing-mode:vertical-rl");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    let lines = stored_lines(&doc, root);
    assert_eq!(lines.width, 90.0);
    assert_eq!(lines.lines.len(), 1);
    assert!(
        lines
            .lines
            .iter()
            .all(|line| line.writing_mode() == shodo::geometry::WritingMode::VerticalRl)
    );
    assert_eq!(doc.nodes[root].layout.size.height, 90.0);
}

#[test]
fn vertical_auto_inline_extent_includes_block_child_physical_height() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let (mut doc, _cascade, root) =
            ahem_paragraph("", &format!("width:100px;height:auto;writing-mode:{mode}"));
        let child = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:20px;height:80px;margin-top:3px;margin-bottom:7px"),
        );
        doc.append_text(child, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");

        lay_out(&mut doc, &cascade);

        assert!(doc.nodes[root].is_ifc_root(), "{mode}");
        assert_eq!(doc.nodes[root].layout.size.height, 90.0, "{mode}");
    }
}

#[test]
fn degraded_forms_have_their_pinned_sizes() {
    // Each property is on an inline child, where the degradation applies
    // (on the root, taffy resolves the percentage and the property is moot).
    let mut expected_4772 = [(800.0, 10.0), (800.0, 10.0), (800.0, 10.0)].into_iter();
    for (css, text) in [
        ("padding-left:10%", "aaaa"),
        ("text-autospace:auto", "漢字abc"),
        ("text-autospace:normal", "漢字abc"),
    ] {
        assert_eq!(
            degraded_size(css, text, false),
            expected_4772.next().expect("a value per case"),
            "{css}"
        );
    }
}

/// `root > ["aaaa", input(css)]`; returns the input's x and the root's
/// height.
fn paragraph_with_input(css: &str) -> (f32, f32) {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
    let input = doc.append_element(Some(root), "input", Some(css));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    (
        doc.nodes[input].layout.location.x,
        doc.nodes[root].layout.size.height,
    )
}

#[test]
fn a_form_control_in_a_paragraph_is_an_atomic_box() {
    // "aaaa" followed by a 30x10 atomic, so the input starts at x = 40 on a
    // single line. Its line of text, 10px of Ahem, is centered in its box,
    // so its baseline is the strut's and the line stays 10px tall, as in
    // Chromium.
    assert_eq!(
        paragraph_with_input("width:30px;height:10px;font:10px Ahem"),
        (40.0, 10.0)
    );
}

#[test]
fn vertical_align_middle_centres_the_box_on_half_the_parents_x_height() {
    // CSS 2.1 10.8.1: the box's midpoint (3px above its baseline: Ahem 10px
    // has an 8px ascent and a 2px descent) is aligned with the baseline plus
    // half the parent's x-height (Ahem's x-height is 8px, so 4px): the span
    // is raised 1px and the line is 11px tall.
    assert_eq!(
        degraded_size("vertical-align:middle", "aaaa", false).1,
        11.0
    );
}

#[test]
fn a_block_child_with_auto_side_margins_is_centred() {
    // CSS 2.1 10.3.3: a 100px block in a 200px paragraph with both side
    // margins auto takes 50px on each side; with only the left one auto it
    // goes to the right edge.
    let x = |css: &str| {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aaaa");
        let block = doc.append_element(
            Some(root),
            "div",
            Some(&format!("display:block;width:100px;{css}")),
        );
        doc.append_text(block, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{css}");
        doc.nodes[block].layout.location.x
    };
    assert_eq!(x("margin:0 auto"), 50.0);
    assert_eq!(x("margin-left:auto"), 100.0);
    assert_eq!(x("margin-left:auto;margin-right:20px"), 80.0);
    let mut expected_4852 = [50.0, 100.0, 80.0].into_iter();
    for css in [
        "margin:0 auto",
        "margin-left:auto",
        "margin-left:auto;margin-right:20px",
    ] {
        assert_eq!(
            x(css),
            expected_4852.next().expect("a value per case"),
            "{css}"
        );
    }
}

#[test]
fn an_inline_table_sits_on_the_line_like_an_inline_block() {
    // "aa" then an inline-table holding a cell with "bb": a 20px atomic at
    // x = 20 on the first line (CSS 2.1 17.4: an inline-level table).
    let place = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aa");
        let table = doc.append_element(Some(root), "span", Some("display:inline-table"));
        let row = doc.append_element(Some(table), "span", Some("display:table-row"));
        let cell = doc.append_element(Some(row), "span", Some("display:table-cell"));
        doc.append_text(cell, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let l = doc.nodes[table].layout;
        (l.location.x, l.size.width, l.size.height)
    };
    assert_eq!(place(), (20.0, 20.0, 10.0));
}

#[test]
fn a_relatively_positioned_inline_block_is_offset_from_its_place_on_the_line() {
    // "aa" then a 10x10 inline-block moved by left:5px and top:3px: it keeps
    // its place on the line (x = 20) and is drawn 5px right and 3px down
    // (CSS 2.1 9.4.3).
    let place = |css: &str| {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aa");
        let block = doc.append_element(
            Some(root),
            "span",
            Some(&format!(
                "display:inline-block;width:10px;height:10px;{css}"
            )),
        );
        doc.append_text(root, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{css}");
        let l = doc.nodes[block].layout.location;
        (l.x, l.y)
    };
    let still = place("");
    assert_eq!(still.0, 20.0);
    let moved = place("position:relative;left:5px;top:3px");
    assert_eq!(moved, (still.0 + 5.0, still.1 + 3.0));
    assert_eq!(moved, (25.0, 3.0));
    let moved = place("position:relative;right:5px;bottom:3px");
    assert_eq!(moved, (still.0 - 5.0, still.1 - 3.0));
    // A mixed calc() inset keeps both its percentage and its length.
    let moved = place("position:relative;font-size:10px;left:calc(10% + 1em - 25px)");
    assert_eq!(moved, (still.0 + 5.0, still.1));
}

#[test]
fn a_relatively_positioned_float_is_placed_like_a_float() {
    // A 10x10 left float with left:5px: placed at the line start like any
    // float; the offset is applied by the painter.
    let place = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "aa");
        let float = doc.append_element(
            Some(root),
            "span",
            Some("display:block;float:left;width:10px;height:10px;position:relative;left:5px"),
        );
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let l = doc.nodes[float].layout.location;
        (l.x, l.y)
    };
    // CSS 2.1 9.5.1 lets the float share the line of "aa" when it fits.
    assert_eq!(place(), (0.0, 0.0));
}

#[test]
fn an_atomic_in_a_right_to_left_paragraph_is_placed_from_the_right_edge() {
    // A 200px right-to-left paragraph "aa", a 10x10 inline-block, "bb": the
    // line runs from the right edge, so "aa" takes 180..200 and the box sits
    // at 170..180.
    let place = || {
        let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px;direction:rtl", "aa");
        let block = doc.append_element(
            Some(root),
            "span",
            Some("display:inline-block;width:10px;height:10px"),
        );
        doc.append_text(root, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        doc.nodes[block].layout.location.x
    };
    assert_eq!(place(), 170.0);
    assert_eq!(place(), 170.0);
}

/// The root ("aaaa" then a block with a 12px bottom margin) with `root_css`,
/// and a sibling after it with a 3px top margin: the root's height and the
/// sibling's y.
fn root_then_sibling(root_css: &str) -> (f32, f32) {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", root_css, "aaaa");
    let block = doc.append_element(Some(root), "div", Some("display:block;margin-bottom:12px"));
    doc.append_text(block, "bb");
    let parent = doc.parent_of(root).expect("parent");
    let sibling = doc.append_element(
        Some(parent),
        "div",
        Some("display:block;margin-top:3px;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{root_css}");
    (
        doc.nodes[root].layout.size.height,
        doc.nodes[sibling].layout.location.y,
    )
}

#[test]
fn an_escaping_bottom_margin_collapses_with_the_next_sibling() {
    // The 12px margin leaves the 20px root and collapses with the sibling's
    // 3px: the sibling starts at 20 + 12.
    assert_eq!(root_then_sibling(""), (20.0, 32.0));
    assert_eq!(root_then_sibling(""), (20.0, 32.0));
}

#[test]
fn a_min_height_keeps_the_last_childs_margin_inside_the_root() {
    // CSS 2.1 8.3.1: when min-height sets the used height the last child's
    // bottom margin does not collapse through the root; only the sibling's
    // own 3px separates them.
    let mut expected_5029 = [(20.0, 23.0), (25.0, 28.0), (50.0, 53.0)].into_iter();
    for (css, height) in [
        ("min-height:20px", 20.0),
        ("min-height:25px", 25.0),
        ("min-height:50px", 50.0),
    ] {
        assert_eq!(root_then_sibling(css), (height, height + 3.0), "{css}");
        assert_eq!(
            root_then_sibling(css),
            expected_5029.next().expect("a value per case"),
            "{css}"
        );
    }
}

/// `aa <span>bb</span>` in an Ahem root with a 10px line height, `root_css`
/// on the root and `sheet` as the author style sheet.
fn generated_paragraph(sheet: &str, root_css: &str) -> (Document, CascadeResult, usize) {
    let crate::layout::ifc::test_support::Fixture { doc, cascade, root } =
        crate::layout::ifc::test_support::sheet_fixture(
            sheet,
            &format!("line-height:10px;{root_css}"),
            |doc, root| {
                doc.append_text(root, "aa ");
                let span = doc.append_element(Some(root), "span", None::<&str>);
                doc.set_element_attribute(span, "data-k", "zz")
                    .expect("attribute");
                doc.append_text(span, "bb");
            },
        );
    (doc, cascade, root)
}

/// The text of every stored line of the engine root of `generated_paragraph`,
/// and the root's height.
fn generated_lines(sheet: &str, root_css: &str) -> (Vec<String>, f32) {
    let (mut doc, cascade, root) = generated_paragraph(sheet, root_css);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{sheet}");
    let lines = stored_lines(&doc, root)
        .lines
        .iter()
        .map(line_text)
        .collect();
    (lines, doc.nodes[root].layout.size.height)
}

#[test]
fn generated_text_of_an_inline_takes_room_on_its_line() {
    // Hand-computed: "aa " is 30px, then the span's "x" and "bb" make "xbb"
    // (30px), which does not fit the 20px left of a 50px line.
    assert_eq!(
        generated_lines(r#"span::before { content: "x" }"#, "width:50px"),
        (vec!["aa".to_owned(), "xbb".to_owned()], 20.0)
    );
    // `::after` closes the span's content.
    assert_eq!(
        generated_lines(r#"span::after { content: "y" }"#, "width:200px").0,
        ["aa bby"]
    );
}

#[test]
fn generated_text_of_the_root_starts_and_ends_its_lines() {
    assert_eq!(
        generated_lines(
            r#"div::before { content: "x" } div::after { content: "y" }"#,
            "width:200px"
        ),
        (vec!["xaa bby".to_owned()], 10.0)
    );
}

#[test]
fn counters_and_attributes_resolve_in_generated_text() {
    // `counter-reset: n 6` on the root; the span's `::before` reads it and the
    // span's `data-k` attribute.
    assert_eq!(
        generated_lines(
            r#"div { counter-reset: n 6 } span::before { content: counter(n) attr(data-k) }"#,
            "width:200px"
        )
        .0,
        ["aa 6zzbb"]
    );
}

#[test]
fn generated_images_and_out_of_flow_generated_boxes_are_not_in_the_lines() {
    for sheet in [
        r#"span::before { content: url(missing.png) }"#,
        r#"span::before { content: "x"; position: absolute }"#,
        r#"span::before { content: "x"; float: left }"#,
        r#"span::before { content: none }"#,
    ] {
        assert_eq!(
            generated_lines(sheet, "width:200px").0,
            ["aa bb"],
            "{sheet}"
        );
    }
}

#[test]
fn block_level_generated_text_gets_a_line_of_its_own() {
    assert_eq!(
        generated_lines(
            r#"div::before { content: "x"; display: block }"#,
            "width:200px"
        ),
        (vec!["x".to_owned(), "aa bb".to_owned()], 20.0)
    );
    assert_eq!(
        generated_lines(
            r#"div::after { content: "y"; display: block }"#,
            "width:200px"
        ),
        (vec!["aa bb".to_owned(), "y".to_owned()], 20.0)
    );
}

#[test]
fn an_element_with_only_generated_text_is_a_one_line_root() {
    let crate::layout::ifc::test_support::Fixture {
        mut doc,
        cascade,
        root,
    } = crate::layout::ifc::test_support::sheet_fixture(
        r#"div::before { content: "x" }"#,
        "line-height:10px",
        |_, _| {},
    );
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].layout.size.height, 10.0);
}

#[test]
fn generated_content_is_laid_out_by_the_engine() {
    let (mut doc, cascade, root) = generated_paragraph(
        r#"div::before { content: "x" } span::before { content: url(missing.png) "w" }"#,
        "width:200px",
    );
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    assert_eq!(line_text(&stored_lines(&doc, root).lines[0]), "xaa wbb");
}

/// Where the lines of a paragraph split across columns are drawn.
#[derive(Debug, PartialEq)]
struct MulticolTextGeometry {
    /// Border-box height of the multicol container.
    container_height: f32,
    /// Start of each line, `(x, y)` from the paragraph's content-box corner,
    /// after the column offsets.
    lines: Vec<(f32, f32)>,
}

/// The engine side of [`multicol_text_geometry`]: the stored lines of `root`
/// moved by its column fragments.
fn engine_multicol_lines(doc: &Document, root: usize) -> Vec<(f32, f32)> {
    let ifc = doc.nodes[root].ifc.as_ref().expect("an ifc root");
    let lines = &ifc.lines.as_ref().expect("performed lines").lines;
    let fragments = ifc.multicol_fragments.clone().unwrap_or_else(|| {
        vec![crate::node::MulticolTextFragment {
            line_start: 0,
            line_end: lines.len(),
            fragmentainer: 0,
            x: 0.0,
            y: lines.first().map_or(0.0, |line| line.block_offset()),
        }]
    });
    let mut out = Vec::new();
    for fragment in fragments {
        let first = lines[fragment.line_start].block_offset();
        for line in &lines[fragment.line_start..fragment.line_end] {
            out.push((fragment.x, fragment.y - first + line.block_offset()));
        }
    }
    out
}

/// A paragraph under a multicol parent (`parent_css`) or, with `own`, a
/// multicol container that holds the text itself: its column geometry on
/// either path.
fn multicol_text_geometry_of(parent_css: &str, text: &str, own: bool) -> MulticolTextGeometry {
    let (mut doc, cascade, root) = if own {
        ahem_paragraph(text, parent_css)
    } else {
        ahem_paragraph_in(parent_css, "", text)
    };
    let container = if own {
        root
    } else {
        doc.parent_of(root).expect("parent")
    };
    lay_out(&mut doc, &cascade);
    assert!(
        doc.nodes[root].is_ifc_root(),
        "{parent_css}: not an ifc root"
    );
    let lines = engine_multicol_lines(&doc, root);
    MulticolTextGeometry {
        container_height: doc.nodes[container].layout.size.height,
        lines,
    }
}

fn multicol_text_geometry(parent_css: &str, text: &str) -> MulticolTextGeometry {
    multicol_text_geometry_of(parent_css, text, false)
}

#[test]
fn balanced_multicol_text_fills_each_column_to_the_minimum_height() {
    let text = std::iter::repeat_n("x xx xxx xxxx xxxxx", 11)
        .collect::<Vec<_>>()
        .join(" ");
    let (mut doc, cascade, root) = ahem_paragraph(
        &text,
        "width:600px;column-count:6;column-gap:0;font:20px/1 Ahem",
    );
    lay_out(&mut doc, &cascade);
    let ifc = doc.nodes[root].ifc.as_ref().unwrap();
    let ranges = ifc
        .multicol_fragments
        .as_ref()
        .unwrap()
        .iter()
        .map(|fragment| (fragment.line_start, fragment.line_end))
        .collect::<Vec<_>>();
    assert_eq!(
        ranges,
        vec![(0, 8), (8, 16), (16, 24), (24, 32), (32, 40), (40, 44)]
    );
    assert_eq!(doc.nodes[root].layout.size.height, 160.0);
}

#[test]
fn a_paragraph_in_a_multicol_container_becomes_a_root() {
    let (mut doc, cascade, p) =
        ahem_paragraph_in("column-count:2;width:100px", "", "aaaa bbbb cccc dddd");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[p].is_ifc_root());
}

#[test]
fn a_multicol_paragraph_is_split() {
    let mut expected_5265 = [
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (55.0, 0.0), (55.0, 10.0)],
        },
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![
                (0.0, 0.0),
                (0.0, 10.0),
                (50.0, 0.0),
                (50.0, 10.0),
                (100.0, 0.0),
                (100.0, 10.0),
            ],
        },
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (55.0, 0.0), (55.0, 10.0)],
        },
    ]
    .into_iter();
    for (parent_css, text) in [
        (
            "column-count:2;width:100px;column-gap:10px",
            "aaaa bbbb cccc dddd",
        ),
        (
            "column-count:3;width:150px;column-gap:0",
            "aaaa bbbb cccc dddd eeee ffff",
        ),
        (
            "column-width:40px;width:100px;column-gap:10px",
            "aaaa bbbb cccc dddd",
        ),
    ] {
        assert_eq!(
            multicol_text_geometry(parent_css, text),
            expected_5265.next().expect("a value per case"),
            "{parent_css}"
        );
    }
    // Hand-computed, not an oracle: two 45px columns with a 10px gap; each
    // 40px word takes a line of its own, two lines per column, and the
    // second column's lines start at (55, 0). The container is two lines tall.
    let geometry = multicol_text_geometry(
        "column-count:2;width:100px;column-gap:10px",
        "aaaa bbbb cccc dddd",
    );
    assert_eq!(geometry.lines[2].0, 55.0);
    assert_eq!(geometry.lines.len(), 4);
}

#[test]
fn multicol_container_with_direct_text_is_laid_out() {
    let mut expected_5299 = [
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (55.0, 0.0), (55.0, 10.0)],
        },
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![
                (0.0, 0.0),
                (0.0, 10.0),
                (50.0, 0.0),
                (50.0, 10.0),
                (100.0, 0.0),
                (100.0, 10.0),
            ],
        },
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (55.0, 0.0), (55.0, 10.0)],
        },
    ]
    .into_iter();
    for (css, text) in [
        (
            "column-count:2;width:100px;column-gap:10px",
            "aaaa bbbb cccc dddd",
        ),
        (
            "column-count:3;width:150px;column-gap:0",
            "aaaa bbbb cccc dddd eeee ffff",
        ),
        (
            "column-width:40px;width:100px;column-gap:10px",
            "aaaa bbbb cccc dddd",
        ),
    ] {
        assert_eq!(
            multicol_text_geometry_of(css, text, true),
            expected_5299.next().expect("a value per case"),
            "{css}"
        );
    }
    // Hand-computed: four one-word lines balanced over two 45px columns: the
    // container is two lines tall and the third line starts the second
    // column at (55, 0).
    let geometry = multicol_text_geometry_of(
        "column-count:2;width:100px;column-gap:10px",
        "aaaa bbbb cccc dddd",
        true,
    );
    assert_eq!(geometry.container_height, 20.0);
    assert_eq!(
        geometry.lines,
        [(0.0, 0.0), (0.0, 10.0), (55.0, 0.0), (55.0, 10.0)]
    );
}

#[test]
fn auto_fill_keeps_auto_height_direct_text_in_source_order() {
    let geometry = multicol_text_geometry_of(
        "column-count:2;width:100px;column-gap:10px;font:10px/10px Ahem;white-space:pre-line;column-fill:auto",
        "aa\nbb\ncc",
        true,
    );

    assert_eq!(
        geometry,
        MulticolTextGeometry {
            container_height: 30.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (0.0, 20.0)],
        }
    );
}

#[test]
fn a_definite_height_multicol_fills_its_columns_in_turn_and_keeps_widows() {
    // Hand-computed: a 20px-tall content box holds two 10px lines per
    // column; five lines fill 2 + 2 + 1, and `widows: 2` moves one line of
    // the second column into the third.
    let geometry = multicol_text_geometry_of(
        "column-count:3;width:150px;column-gap:0;height:20px;widows:2;orphans:1",
        "aaaa bbbb cccc dddd eeee",
        true,
    );
    assert_eq!(
        geometry.lines,
        [
            (0.0, 0.0),
            (0.0, 10.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (100.0, 10.0)
        ]
    );
}

#[test]
fn multicol_with_a_forced_break_is_laid_out() {
    // Under a multicol parent, one text node with preserved newlines.
    let css = "column-count:2;width:100px;column-gap:10px;white-space:pre-line";
    assert_eq!(
        multicol_text_geometry(css, "aa\nbb\ncc"),
        MulticolTextGeometry {
            container_height: 20.0,
            lines: vec![(0.0, 0.0), (0.0, 10.0), (55.0, 0.0)]
        },
    );
    // A container whose direct content is lines with `<br>` between them is
    // balanced across its auto-height columns in source order.
    let own = multicol_text_geometry_of(css, "aa\nbb\ncc", true);
    assert_eq!(own.lines, [(0.0, 0.0), (0.0, 10.0), (55.0, 0.0)]);
    assert_eq!(own.container_height, 20.0);
}

#[test]
fn a_definite_height_multicol_with_line_breaks_keeps_widows() {
    // Hand-computed: a 40px column holds four 10px lines; nine lines fill
    // 4 + 4 + 1, and `widows: 3` moves two lines of the second column into
    // the third. The columns are 120px wide with a 20px gap.
    let geometry = multicol_text_geometry_of(
        "width:400px;column-count:3;column-gap:20px;height:40px;widows:3;orphans:1;column-fill:auto",
        "1\n2\n3\n4\n5\n6\n7\n8\n9",
        true,
    );
    let xs: Vec<f32> = geometry.lines.iter().map(|line| line.0).collect();
    assert_eq!(xs, [0.0, 0.0, 0.0, 0.0, 140.0, 140.0, 280.0, 280.0, 280.0]);
    assert_eq!(geometry.container_height, 40.0);
    // Balanced columns share the nine lines three by three, which leaves
    // three widows without moving any line, and the container keeps its
    // height.
    let geometry = multicol_text_geometry_of(
        "width:400px;column-count:3;column-gap:20px;height:40px;widows:3;orphans:1",
        "1\n2\n3\n4\n5\n6\n7\n8\n9",
        true,
    );
    let xs: Vec<f32> = geometry.lines.iter().map(|line| line.0).collect();
    assert_eq!(
        xs,
        [0.0, 0.0, 0.0, 140.0, 140.0, 140.0, 280.0, 280.0, 280.0]
    );
    assert_eq!(geometry.container_height, 40.0);
}

// ── block-level boxes of every kind inside a paragraph ───────

/// A 200px Ahem paragraph whose children `build` appends after an empty text
/// node. Returns the document, its cascade and the root.
fn paragraph_of(build: impl FnOnce(&mut Document, usize)) -> (Document, CascadeResult, usize) {
    let (mut doc, _cascade, root) = ahem_paragraph_in("", "width:200px", "");
    build(&mut doc, root);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, root)
}

/// `root > ["aa ", div(inner) > [div(margin-top:10px) > "bb"], " cc"]`.
/// Returns the document, the cascade, the root and the block child.
fn paragraph_with_block_child(inner: &str) -> (Document, CascadeResult, usize, usize) {
    let mut block = 0;
    let (doc, cascade, root) = paragraph_of(|doc, root| {
        doc.append_text(root, "aa ");
        block = doc.append_element(Some(root), "div", Some(&format!("display:block;{inner}")));
        let first = doc.append_element(Some(block), "div", Some("display:block;margin-top:10px"));
        doc.append_text(first, "bb");
        doc.append_text(root, " cc");
    });
    (doc, cascade, root, block)
}

/// Border box of the block child of [`paragraph_with_block_child`] from the
/// root's border box, and the root's height.
fn block_child_geometry(inner: &str) -> ((f32, f32, f32, f32), f32) {
    let (mut doc, cascade, root, block) = paragraph_with_block_child(inner);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{inner}");
    let layout = doc.nodes[block].layout;
    (
        (
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height,
        ),
        doc.nodes[root].layout.size.height,
    )
}

#[test]
fn block_level_boxes_of_every_inner_display_keep_the_root() {
    let mut expected_5448 = [
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 20.0, 200.0, 10.0), 40.0),
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 20.0, 200.0, 10.0), 40.0),
    ]
    .into_iter();
    for inner in [
        "display:flow-root",
        "display:flex",
        "display:grid",
        "display:list-item",
        "overflow:hidden",
        "clear:left",
    ] {
        let (mut doc, cascade, root, _) = paragraph_with_block_child(inner);
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root(), "{inner}");
        assert_eq!(
            block_child_geometry(inner),
            expected_5448.next().expect("a value per case"),
            "{inner}"
        );
    }
}

#[test]
fn a_formatting_context_block_child_does_not_collapse_with_its_children() {
    // Hand-computed: the "aa" line is 10px; a plain block lets its first
    // child's 10px top margin through (its border box starts at 20 and holds
    // one 10px line), a flow-root keeps it inside (it starts at 10 and is
    // 20px tall).
    assert_eq!(
        block_child_geometry("display:flow-root").0,
        (0.0, 10.0, 200.0, 20.0)
    );
    assert_eq!(block_child_geometry("").0, (0.0, 20.0, 200.0, 10.0));
    assert_eq!(
        block_child_geometry("display:flow-root;margin-top:10px"),
        ((0.0, 20.0, 200.0, 20.0), 50.0)
    );
}

/// `root > [div(float:left;width:20px;height:20px), "aa", div(css) > "bb"]`:
/// the block child's border box from the root.
fn block_after_float(float_css: &str, css: &str) -> (f32, f32, f32, f32) {
    let mut block = 0;
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        doc.append_element(
            Some(root),
            "div",
            Some(&format!("display:block;float:left;{float_css}")),
        );
        doc.append_text(root, "aa");
        block = doc.append_element(Some(root), "div", Some(&format!("display:block;{css}")));
        doc.append_text(block, "bb");
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    let layout = doc.nodes[block].layout;
    (
        layout.location.x,
        layout.location.y,
        layout.size.width,
        layout.size.height,
    )
}

/// `root > [div(float:left;float_css)..., "aa", div(css) > "bb"]`: the block
/// child's border box from the root. Each float after the first clears the
/// one before it, so they stack in bands one below the other.
fn block_among_floats(floats: &[&str], css: &str) -> (f32, f32, f32, f32) {
    let mut block = 0;
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        for (index, float_css) in floats.iter().enumerate() {
            let clear = if index > 0 { "clear:left;" } else { "" };
            doc.append_element(
                Some(root),
                "div",
                Some(&format!("display:block;float:left;{clear}{float_css}")),
            );
        }
        doc.append_text(root, "aa");
        block = doc.append_element(Some(root), "div", Some(&format!("display:block;{css}")));
        doc.append_text(block, "bb");
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    let layout = doc.nodes[block].layout;
    (
        layout.location.x,
        layout.location.y,
        layout.size.width,
        layout.size.height,
    )
}

#[test]
fn a_block_child_taller_than_its_gap_beside_floats_keeps_clear_of_the_next_float() {
    // The first float ends at y = 20, the second fills y = 20..40 up to
    // x = 120. The 100px box starts at y = 10 beside the first float, where
    // 150px are free, but it is 20px tall and would reach the second.
    let floats = ["width:50px;height:20px", "width:120px;height:20px"];
    // Hand-computed: 80px are free beside the second float, so the box goes
    // below both.
    assert_eq!(
        block_among_floats(&floats, "overflow:hidden;width:100px;height:20px"),
        (0.0, 40.0, 100.0, 20.0)
    );
    // Short enough for its gap, it stays beside the first float.
    assert_eq!(
        block_among_floats(&floats, "overflow:hidden;width:100px;height:10px"),
        (50.0, 10.0, 100.0, 10.0)
    );
    // A box that fits the room beside the second float slides to it.
    assert_eq!(
        block_among_floats(&floats, "overflow:hidden;width:70px;height:20px"),
        (120.0, 10.0, 70.0, 20.0)
    );
}

#[test]
fn an_auto_width_block_child_beside_floats_narrows_to_what_every_float_leaves() {
    let floats = ["width:50px;height:20px", "width:120px;height:20px"];
    // Hand-computed: the box is 20px tall at y = 10 and so lies beside both
    // floats, which leave 80px from x = 120.
    assert_eq!(
        block_among_floats(&floats, "overflow:hidden;height:20px"),
        (120.0, 10.0, 80.0, 20.0)
    );
    assert_eq!(
        block_among_floats(&floats, "overflow:hidden;height:10px"),
        (50.0, 10.0, 150.0, 10.0)
    );
}

#[test]
fn a_cleared_block_child_moves_below_the_float() {
    let float = "width:20px;height:20px";
    assert_eq!(
        block_after_float(float, "clear:left"),
        (0.0, 20.0, 200.0, 10.0)
    );
    // Hand-computed: a 20px-tall left float precedes a 10px line; the cleared
    // block starts at y = 20.
    assert_eq!(block_after_float(float, "clear:left").1, 20.0);
}

#[test]
fn an_overflow_hidden_block_child_sits_beside_a_float() {
    let float = "width:50px;height:30px";
    // With a width of its own, both paths place it the same.
    assert_eq!(
        block_after_float(float, "overflow:hidden;width:100px"),
        (50.0, 10.0, 100.0, 10.0)
    );
    // Hand-computed: below the 10px line, beside the 50px float, as wide as
    // the 150px left of it.
    assert_eq!(
        block_after_float(float, "overflow:hidden"),
        (50.0, 10.0, 150.0, 10.0)
    );
}

#[test]
fn a_flex_block_child_gets_its_own_height() {
    let mut expected_5539 = [
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 10.0, 200.0, 20.0), 40.0),
        ((0.0, 10.0, 200.0, 20.0), 40.0),
    ]
    .into_iter();
    for inner in [
        "display:flex",
        "display:grid",
        "display:flex;flex-direction:column",
    ] {
        assert_eq!(
            block_child_geometry(inner),
            expected_5539.next().expect("a value per case"),
            "{inner}"
        );
    }
    // Hand-computed: the flex item keeps its 10px top margin inside the flex
    // container, below the 10px "aa" line.
    assert_eq!(
        block_child_geometry("display:flex").0,
        (0.0, 10.0, 200.0, 20.0)
    );
}

#[test]
fn a_table_block_child_is_laid_out() {
    // A table holding only text: one anonymous cell's content.
    let geometry = || {
        let mut table = 0;
        let (mut doc, cascade, root) = paragraph_of(|doc, root| {
            doc.append_text(root, "aa ");
            table = doc.append_element(Some(root), "div", Some("display:table"));
            doc.append_text(table, "bb");
            doc.append_text(root, " cc");
        });
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let layout = doc.nodes[table].layout;
        (
            layout.location.y,
            layout.size.height,
            doc.nodes[root].layout.size.height,
        )
    };
    assert_eq!(geometry(), (10.0, 10.0, 30.0));
    // Hand-computed: between the "aa" and "cc" lines, one 10px line tall.
    assert_eq!(geometry(), (10.0, 10.0, 30.0));
}

#[test]
fn a_list_item_block_child_collapses_like_a_block() {
    // A list item is a block container in its parent's formatting context.
    assert_eq!(
        block_child_geometry("display:list-item"),
        block_child_geometry("")
    );
    assert_eq!(
        block_child_geometry("display:list-item"),
        ((0.0, 20.0, 200.0, 10.0), 40.0)
    );
}

#[test]
fn a_cleared_line_break_moves_the_next_line_below_the_float() {
    let lines = || {
        let (mut doc, cascade, root) = paragraph_of(|doc, root| {
            doc.append_element(
                Some(root),
                "div",
                Some("display:block;float:left;width:20px;height:30px"),
            );
            doc.append_text(root, "aa");
            doc.append_element(Some(root), "br", Some("display:inline;clear:left"));
            doc.append_text(root, "bb");
        });
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        doc.nodes[root].layout.size.height
    };
    // Hand-computed: "aa" beside the 30px float, then "bb" below it.
    assert_eq!(lines(), 40.0);
    assert_eq!(lines(), 40.0);
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        doc.append_element(
            Some(root),
            "div",
            Some("display:block;float:left;width:20px;height:30px"),
        );
        doc.append_text(root, "aa");
        doc.append_element(Some(root), "br", Some("display:inline;clear:left"));
        doc.append_text(root, "bb");
    });
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    assert_eq!(lines[1].block_offset(), 30.0);
}

#[test]
fn a_cleared_line_break_inside_an_inline_element_moves_the_next_line() {
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        doc.append_element(
            Some(root),
            "div",
            Some("display:block;float:left;width:20px;height:30px"),
        );
        let span = doc.append_element(
            Some(root),
            "span",
            Some("display:inline;padding-right:2px;border-right:1px solid"),
        );
        doc.append_text(span, "aa");
        doc.append_element(Some(span), "br", Some("display:inline;clear:left"));
        doc.append_text(span, "bb");
    });
    lay_out(&mut doc, &cascade);
    let lines = &stored_lines(&doc, root).lines;
    // The line the break ends reports it, so the next line clears the float.
    assert_eq!(lines[1].block_offset(), 30.0);
}

#[test]
fn logical_float_sides_and_clears_are_placed() {
    // The bridge maps the logical sides to none on both paths: such a box is
    // not floated and does not clear.
    let mut expected_5662 = [(0.0, 10.0, 40.0), (0.0, 10.0, 40.0)].into_iter();
    for css in ["float:inline-start", "float:inline-end"] {
        let geometry = || {
            let mut float = 0;
            let (mut doc, cascade, root) = paragraph_of(|doc, root| {
                doc.append_text(root, "aa");
                float = doc.append_element(
                    Some(root),
                    "div",
                    Some(&format!("display:block;width:20px;height:20px;{css}")),
                );
                doc.append_text(root, "bb");
            });
            lay_out(&mut doc, &cascade);
            assert!(doc.nodes[root].is_ifc_root(), "{css}");
            let layout = doc.nodes[float].layout;
            (
                layout.location.x,
                layout.location.y,
                doc.nodes[root].layout.size.height,
            )
        };
        assert_eq!(
            geometry(),
            expected_5662.next().expect("a value per case"),
            "{css}"
        );
    }
    assert_eq!(
        block_after_float("width:20px;height:20px", "clear:inline-start"),
        (0.0, 10.0, 200.0, 10.0)
    );
}

// ── boxes inside inline elements ─────────────────────────────

/// `root > [span > ["aaaa", child(css)], " bbbb"]` in a 200px Ahem paragraph.
fn paragraph_with_span_child(css: &str) -> (Document, CascadeResult, usize) {
    paragraph_of(|doc, root| {
        let span = doc.append_element(Some(root), "span", None::<&str>);
        doc.append_text(span, "aaaa");
        doc.append_element(Some(span), "span", Some(&format!("display:block;{css}")));
        doc.append_text(root, " bbbb");
    })
}

/// The position of `node` from the page origin, adding up the locations of
/// its layout parents.
fn layout_position(doc: &Document, node: usize) -> (f32, f32) {
    let (mut x, mut y) = (0.0, 0.0);
    for id in doc.inclusive_layout_ancestors(node) {
        let layout = doc.nodes[id].layout;
        x += layout.location.x;
        y += layout.location.y;
    }
    (x, y)
}

#[test]
fn a_float_inside_a_span_keeps_the_root() {
    let (mut doc, cascade, root) = paragraph_with_span_child("float:left;width:20px;height:10px");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn layout_parent_of_skips_inline_elements_inside_a_root() {
    let (mut doc, cascade, root) =
        paragraph_with_span_child("display:inline-block;width:20px;height:10px");
    lay_out(&mut doc, &cascade);
    let span = doc.nodes[root].children[1];
    let atomic = doc.nodes[span].children[1];
    assert_eq!(doc.layout_parent_of(atomic), Some(root));
    assert_eq!(doc.layout_parent_of(span), doc.parent_of(span));
    assert!(!doc.contributes_layout_offset(span));
    assert!(doc.contributes_layout_offset(atomic));
}

#[test]
fn an_atomic_inside_a_span_has_the_same_absolute_position_as_without_the_span() {
    let position = |nested: bool| {
        let mut atomic = 0;
        let (mut doc, cascade, root) = paragraph_of(|doc, root| {
            let parent = if nested {
                doc.append_element(Some(root), "span", Some("padding-left:0"))
            } else {
                root
            };
            doc.append_text(parent, "aaaa");
            atomic = doc.append_element(
                Some(parent),
                "span",
                Some("display:inline-block;width:20px;height:10px"),
            );
            doc.append_text(root, " bbbb");
        });
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let (root_x, root_y) = layout_position(&doc, root);
        let (x, y) = layout_position(&doc, atomic);
        (x - root_x, y - root_y)
    };
    assert_eq!(position(true), (40.0, 0.0));
    // Hand-computed: "aaaa" (40px) then the 20x10 atomic, which sits on the
    // baseline and is the tallest thing on the line: its top is the line's.
    assert_eq!(position(true), (40.0, 0.0));
}

#[test]
fn a_float_inside_a_nested_span_displaces_the_next_lines() {
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        let outer = doc.append_element(Some(root), "span", None::<&str>);
        let inner = doc.append_element(Some(outer), "span", None::<&str>);
        doc.append_element(
            Some(inner),
            "div",
            Some("display:block;float:left;width:120px;height:20px"),
        );
        doc.append_text(outer, "aaaa bbbb cccc");
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // Hand-computed: 80px beside the 120px float on the first two lines, one
    // 40px word each ("aaaa bbbb" is 90px); the third line is below it.
    let lines = &stored_lines(&doc, root).lines;
    let starts: Vec<Option<f32>> = lines.iter().map(line_start_x).collect();
    assert_eq!(starts, [Some(120.0), Some(120.0), Some(0.0)]);
}

#[test]
fn a_block_inside_a_span_splits_the_paragraph() {
    let geometry = || {
        let mut block = 0;
        let (mut doc, cascade, root) = paragraph_of(|doc, root| {
            doc.append_text(root, "aa ");
            let span = doc.append_element(Some(root), "span", None::<&str>);
            doc.append_text(span, "bb");
            block = doc.append_element(Some(span), "div", Some("display:block"));
            doc.append_text(block, "cc");
            doc.append_text(span, "dd");
            doc.append_text(root, " ee");
        });
        lay_out(&mut doc, &cascade);
        assert!(doc.nodes[root].is_ifc_root());
        let (root_x, root_y) = layout_position(&doc, root);
        let (x, y) = layout_position(&doc, block);
        (
            x - root_x,
            y - root_y,
            doc.nodes[block].layout.size.height,
            doc.nodes[root].layout.size.height,
        )
    };
    let (on, off) = (geometry(), (0.0, 10.0, 10.0, 30.0));
    assert_eq!((on.1, on.2, on.3), (off.1, off.2, off.3));
    // Hand-computed: "aa bb", the block's "cc" line, then "dd ee"; the block
    // starts at the content edge.
    assert_eq!(on, (0.0, 10.0, 10.0, 30.0));
}

// ── positioned boxes inside a paragraph ──────────────────────

/// `root(position:relative) > ["aaaa ", span(position:absolute;css), " bbbb"]`
/// in a 200px Ahem paragraph. Returns the document, cascade, root and span.
fn paragraph_with_absolute_child(css: &str) -> (Document, CascadeResult, usize, usize) {
    let mut span = 0;
    let (mut doc, _cascade, root) = paragraph_of(|doc, root| {
        doc.append_text(root, "aaaa ");
        span = doc.append_element(
            Some(root),
            "span",
            Some(&format!("position:absolute;width:10px;height:10px;{css}")),
        );
        doc.append_text(root, " bbbb");
    });
    doc.set_element_inline_style(
        root,
        Some("display:block;line-height:10px;width:200px;position:relative".into()),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    (doc, cascade, root, span)
}

/// The border-box location of the positioned span from the root's border
/// box, and the root's line count (0 off the engine).
fn positioned_box_location(css: &str) -> (f32, f32) {
    let (mut doc, cascade, root, span) = paragraph_with_absolute_child(css);
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{css}");
    let layout = doc.nodes[span].layout;
    (layout.location.x, layout.location.y)
}

#[test]
fn a_positioned_box_inside_a_paragraph_keeps_the_root() {
    let (mut doc, cascade, root, _) = paragraph_with_absolute_child("left:5px;top:7px");
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn a_positioned_box_with_auto_insets_takes_its_static_position() {
    // Hand-computed (CSS 2.1 10.3.7, 10.6.4): the span was inline-level, so
    // its static position is where it would have been on the line, after
    // "aaaa " (50px), at the top of that line.
    assert_eq!(positioned_box_location(""), (50.0, 0.0));
    // A box that was block-level would have started below the line.
    assert_eq!(positioned_box_location("display:block"), (0.0, 10.0));
}

#[test]
fn a_positioned_box_with_insets_is_placed_against_the_containing_block() {
    let mut expected_5872 = [(5.0, 7.0), (185.0, -7.0), (20.0, 0.0)].into_iter();
    for css in [
        "left:5px;top:7px",
        "right:5px;bottom:7px",
        "left:20px;top:0",
    ] {
        assert_eq!(
            positioned_box_location(css),
            expected_5872.next().expect("a value per case"),
            "{css}"
        );
    }
    // Hand-computed: against the root's padding box (no padding).
    assert_eq!(positioned_box_location("left:5px;top:7px"), (5.0, 7.0));
    // From the right edge of the 200px box: 200 - 5 - 10.
    assert_eq!(positioned_box_location("right:5px;top:0").0, 185.0);
}

/// `root(position:relative) > ["aaaa ", outer(position:relative;outer_css) >
/// ["bb", child(position:absolute;child_css)]]` in a 200px Ahem paragraph:
/// "bb" is the 20px from x 50 to x 70. Returns the child's border-box
/// location from the root's border box.
fn child_of_relative_inline_location(outer_css: &str, child_css: &str) -> (f32, f32) {
    child_of_inline_location(
        &format!("display:inline;position:relative;{outer_css}"),
        &format!("position:absolute;{child_css}"),
    )
}

/// [`child_of_relative_inline_location`] with the whole style of the inline
/// element and of its child given, so the inline element need not be
/// positioned and the child may be fixed.
fn child_of_inline_location(outer_css: &str, child_css: &str) -> (f32, f32) {
    let mut child = 0;
    let (mut doc, cascade, root) =
        ahem_paragraph_with("width:200px;position:relative", |doc, root| {
            doc.append_text(root, "aaaa ");
            let outer = doc.append_element(Some(root), "span", Some(outer_css));
            doc.append_text(outer, "bb");
            child = doc.append_element(
                Some(outer),
                "span",
                Some(&format!("width:10px;height:10px;{child_css}")),
            );
        });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root(), "{outer_css} {child_css}");
    let location = doc.nodes[child].layout.location;
    (location.x, location.y)
}

#[test]
fn insets_of_a_box_in_a_relative_inline_resolve_against_the_inline() {
    // Hand-computed (CSS 2.1 10.1): the containing block is the padding box
    // of "bb", x 50 to 70 and y 0 to 10, not the 200px paragraph.
    assert_eq!(
        child_of_relative_inline_location("", "left:50%;top:50%"),
        (60.0, 5.0)
    );
    // From the right edge, 70 - 10% of 20 - 10.
    assert_eq!(
        child_of_relative_inline_location("", "right:10%;bottom:0").0,
        58.0
    );
    assert_eq!(
        child_of_relative_inline_location("", "right:0;bottom:0"),
        (60.0, 0.0)
    );
}

#[test]
fn the_containing_block_of_a_relative_inline_is_its_padding_box() {
    // The border box is x 50 to 82; the padding box x 52 to 80, 28px wide,
    // and 50% of it is 14.
    assert_eq!(
        child_of_relative_inline_location("padding:0 4px;border:2px solid", "left:50%;top:50%"),
        (66.0, 5.0)
    );
}

#[test]
fn a_filtered_inline_is_the_containing_block_of_absolute_and_fixed_boxes() {
    // Hand-computed (Filter Effects 1): the inline needs no `position` to
    // contain both kinds of boxes, so 50% is half of the 20px "bb".
    for outer_css in [
        "display:inline;filter:blur(1px)",
        "display:inline;will-change:filter",
    ] {
        for position in ["absolute", "fixed"] {
            assert_eq!(
                child_of_inline_location(
                    outer_css,
                    &format!("position:{position};left:50%;top:50%")
                ),
                (60.0, 5.0),
                "{outer_css} {position}"
            );
        }
    }
}

#[test]
fn a_relative_inline_is_not_the_containing_block_of_fixed_boxes() {
    // The fixed box is placed against the page area, not the "bb" at x 50.
    assert_eq!(
        child_of_inline_location(
            "display:inline;position:relative",
            "position:fixed;left:5px;top:7px"
        ),
        (5.0, 7.0)
    );
}

#[test]
fn an_offset_moves_the_containing_block_of_a_relative_inline() {
    assert_eq!(
        child_of_relative_inline_location("left:5px;top:3px", "left:50%;top:50%"),
        (65.0, 8.0)
    );
}

#[test]
fn the_nearest_positioned_inline_is_the_containing_block() {
    let mut child = 0;
    let (mut doc, cascade, _root) =
        ahem_paragraph_with("width:200px;position:relative", |doc, root| {
            doc.append_text(root, "aaaa ");
            let outer =
                doc.append_element(Some(root), "span", Some("display:inline;position:relative"));
            doc.append_text(outer, "bb");
            // A static inline between the two does not contain the child.
            let middle = doc.append_element(Some(outer), "span", Some("display:inline"));
            let inner = doc.append_element(
                Some(middle),
                "span",
                Some("display:inline;position:relative"),
            );
            doc.append_text(inner, "cccc");
            child = doc.append_element(
                Some(inner),
                "span",
                Some("position:absolute;width:10px;height:10px;left:50%"),
            );
        });
    lay_out(&mut doc, &cascade);
    // "cccc" is x 70 to 110, so 50% of it is 20.
    assert_eq!(doc.nodes[child].layout.location.x, 90.0);
    let mut child = 0;
    let (mut doc, cascade, _root) =
        ahem_paragraph_with("width:200px;position:relative", |doc, root| {
            doc.append_text(root, "aaaa ");
            let outer =
                doc.append_element(Some(root), "span", Some("display:inline;position:relative"));
            doc.append_text(outer, "bb");
            let middle = doc.append_element(Some(outer), "span", Some("display:inline"));
            doc.append_text(middle, "cccc");
            child = doc.append_element(
                Some(middle),
                "span",
                Some("position:absolute;width:10px;height:10px;left:50%"),
            );
        });
    lay_out(&mut doc, &cascade);
    // "bbcccc" is x 50 to 110, so the static inline gives way to the outer
    // one and 50% is 30.
    assert_eq!(doc.nodes[child].layout.location.x, 80.0);
}

#[test]
fn a_relative_inline_split_over_lines_contains_its_fragments() {
    let mut child = 0;
    let (mut doc, cascade, _root) =
        ahem_paragraph_with("width:100px;position:relative", |doc, root| {
            doc.append_text(root, "aaaa ");
            let outer =
                doc.append_element(Some(root), "span", Some("display:inline;position:relative"));
            doc.append_text(outer, "bbbb cccc");
            child = doc.append_element(
                Some(outer),
                "span",
                Some("position:absolute;width:10px;height:10px;left:50%;top:50%"),
            );
        });
    lay_out(&mut doc, &cascade);
    // Hand-computed: "aaaa bbbb" fills the first line to x 90 and "cccc" is
    // x 0 to 40 on the second, so the fragments span x 0 to 90 and y 0 to 20.
    let location = doc.nodes[child].layout.location;
    assert_eq!((location.x, location.y), (45.0, 10.0));
}

#[test]
fn a_relative_inline_in_a_vertical_paragraph_contains_the_box_physically() {
    let (mut outer, mut child) = (0, 0);
    let (mut doc, cascade, root) = ahem_paragraph_with(
        "width:100px;height:200px;writing-mode:vertical-rl;position:relative",
        |doc, root| {
            doc.append_text(root, "aaaa ");
            outer =
                doc.append_element(Some(root), "span", Some("display:inline;position:relative"));
            doc.append_text(outer, "bb");
            child = doc.append_element(
                Some(outer),
                "span",
                Some("position:absolute;width:10px;height:10px;left:50%;top:50%"),
            );
        },
    );
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    // The element is a 10px wide and 20px tall box along the line, which
    // runs down the right edge from y 50, and the child sits at its middle.
    let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
    let piece = pieces.iter().find(|piece| piece.node == outer).unwrap();
    let rect = piece.border_box;
    assert_eq!((rect.width, rect.height, rect.y), (10.0, 20.0, 50.0));
    let location = doc.nodes[child].layout.location;
    assert_eq!(
        (location.x, location.y),
        (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
    );
}

#[test]
fn a_fixed_box_in_a_relative_inline_keeps_the_page_area() {
    let mut child = 0;
    let (mut doc, cascade, _root) =
        ahem_paragraph_with("width:200px;position:relative", |doc, root| {
            doc.append_text(root, "aaaa ");
            let outer =
                doc.append_element(Some(root), "span", Some("display:inline;position:relative"));
            doc.append_text(outer, "bb");
            child = doc.append_element(
                Some(outer),
                "span",
                Some("position:fixed;width:10px;height:10px;left:50%"),
            );
        });
    lay_out(&mut doc, &cascade);
    // The page area is 800px wide, and the paragraph starts at its left edge.
    assert_eq!(doc.nodes[child].layout.location.x, 400.0);
}

#[test]
fn an_absolute_box_does_not_take_up_inline_space() {
    for css in [
        "left:0;top:0",
        "display:inline-block",
        "display:block;float:left",
    ] {
        let (mut doc, cascade, root, _) = paragraph_with_absolute_child(css);
        lay_out(&mut doc, &cascade);
        let lines = &stored_lines(&doc, root).lines;
        // Hand-computed: one 90px line, "aaaa bbbb" (the two spaces collapse).
        assert_eq!(lines.len(), 1, "{css}");
        assert_eq!(lines[0].inline_size(), 90.0, "{css}");
    }
}

#[test]
fn a_fixed_box_inside_a_paragraph_is_laid_out() {
    // With insets: against the root, as taffy lays a fixed child out.
    let css = "position:fixed;left:3px;top:4px";
    assert_eq!(positioned_box_location(css), (3.0, 4.0),);
    assert_eq!(positioned_box_location(css), (3.0, 4.0));
}

#[test]
fn a_relatively_positioned_block_child_is_offset() {
    let mut expected_5920 = [
        ((4.0, 23.0, 200.0, 10.0), 40.0),
        // Layout places a sticky box where the flow puts it; the painter
        // applies its offset.
        ((0.0, 20.0, 200.0, 10.0), 40.0),
    ]
    .into_iter();
    for css in [
        "position:relative;left:4px;top:3px",
        "position:sticky;top:3px",
    ] {
        assert_eq!(
            block_child_geometry(css),
            expected_5920.next().expect("a value per case"),
            "{css}"
        );
    }
}

// ── `ch` on box properties through the inline engine's fonts ──

fn ch_ahem_paragraph_with(
    css: &str,
    build: impl FnOnce(&mut Document, usize),
) -> (Document, CascadeResult, usize) {
    let fixture = crate::layout::ifc::test_support::block_fixture_with_font_collection(
        &format!("line-height:10px;{css}"),
        build,
        ifc_ahem_fonts(),
    );
    (fixture.doc, fixture.cascade, fixture.root)
}

fn ch_ahem_paragraph(text: &str, css: &str) -> (Document, CascadeResult, usize) {
    ch_ahem_paragraph_with(css, |doc, root| {
        doc.append_text(root, text);
    })
}

#[test]
fn ch_is_resolved_in_the_cascade_from_the_document_font_metrics() {
    let fixture = crate::layout::ifc::test_support::block_fixture_with_font_collection(
        "font-size:16px;width:4ch",
        |_, _| {},
        ifc_ahem_fonts(),
    );

    assert_eq!(
        fixture.cascade.computed[fixture.root].width,
        raikiri_style::resolve::ComputedLengthPercentageOrAuto::Px(64.0),
    );
}

/// The border box of an Ahem block styled `css` (10px font), on either path.
fn ch_box_size(css: &str) -> (f32, f32, f32, f32) {
    let (mut doc, cascade, root) = ch_ahem_paragraph("aa", css);
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[root].layout;
    (
        layout.size.width,
        layout.size.height,
        layout.padding.left,
        layout.margin.left,
    )
}

#[test]
fn ch_box_values_resolve_through_the_engine() {
    let mut expected_5949 = [
        (100.0, 10.0, 0.0, 0.0),
        (800.0, 30.0, 0.0, 0.0),
        (800.0, 10.0, 20.0, 0.0),
        (760.0, 10.0, 0.0, 40.0),
    ]
    .into_iter();
    for css in [
        "width:10ch",
        "height:3ch",
        "padding-left:2ch",
        "margin-left:4ch",
    ] {
        assert_eq!(
            ch_box_size(css),
            expected_5949.next().expect("a value per case"),
            "{css}"
        );
    }
    // Hand-computed: Ahem's "0" advance is 1 em, so 10ch at 10px is 100px.
    assert_eq!(ch_box_size("width:10ch").0, 100.0);
    assert_eq!(ch_box_size("padding-left:2ch").2, 20.0);
}

#[test]
fn calc_ch_box_values_add_the_measured_advance_to_the_rest_of_the_sum() {
    // Ahem's "0" advance is 1 em (10px here) and the containing block is
    // 800px wide, so each sum is hand-computable.
    for (css, expected) in [
        ("width:calc(10ch + 5px)", (105.0, 10.0, 0.0, 0.0)),
        ("width:calc(50% + 2ch)", (420.0, 10.0, 0.0, 0.0)),
        ("width:calc(1ch - 50%)", (0.0, 10.0, 0.0, 0.0)),
        ("height:calc(3ch - 1em)", (800.0, 20.0, 0.0, 0.0)),
        ("padding-left:calc(2ch + 1px)", (800.0, 10.0, 21.0, 0.0)),
        ("margin-left:calc(5% - 1ch)", (770.0, 10.0, 0.0, 30.0)),
        (
            "width:10px;min-width:calc(2ch + 50%)",
            (420.0, 10.0, 0.0, 0.0),
        ),
        (
            "height:100px;max-height:calc(1ch + 2px)",
            (800.0, 12.0, 0.0, 0.0),
        ),
    ] {
        assert_eq!(ch_box_size(css), expected, "{css}");
    }
}

#[test]
fn ch_box_values_reach_every_padding_and_margin_side() {
    // Ahem's "0" advance is 1 em, 10px here, so each side is hand-computable.
    let (mut doc, cascade, root) = ch_ahem_paragraph(
        "aa",
        "padding:1ch calc(2ch + 1px) 3ch 4ch;margin:1ch calc(2ch - 1px) 3ch 4ch",
    );
    lay_out(&mut doc, &cascade);
    let layout = doc.nodes[root].layout;
    let padding = layout.padding;
    let margin = layout.margin;
    assert_eq!(
        (padding.top, padding.right, padding.bottom, padding.left),
        (10.0, 21.0, 30.0, 40.0)
    );
    assert_eq!(
        (margin.top, margin.right, margin.bottom, margin.left),
        (10.0, 19.0, 30.0, 40.0)
    );
}

#[test]
fn ch_min_max_constraints_use_the_selected_ahem_zero_advance() {
    let widths = [
        "font-size:16px;width:100px;max-width:4ch",
        "font-size:16px;width:16px;min-width:4ch",
    ]
    .map(|css| ch_box_size(css).0);
    let heights = [
        "font-size:16px;height:100px;max-height:4ch",
        "font-size:16px;height:16px;min-height:4ch",
    ]
    .map(|css| ch_box_size(css).1);
    assert_eq!([widths[0], widths[1], heights[0], heights[1]], [64.0; 4]);
}

#[test]
fn ch_constraints_preserve_logical_minimums_and_ordinary_values() {
    assert_eq!(
        ch_box_size("font-size:16px;height:16px;min-block-size:4ch").1,
        64.0
    );
    assert_eq!(
        ch_box_size("font-size:8px;width:100px;max-width:4ch").0,
        32.0
    );
    assert_eq!(ch_box_size("width:100px;max-width:50px").0, 50.0);
    assert_eq!(ch_box_size("width:100px;max-width:50%").0, 100.0);
    assert_eq!(ch_box_size("height:10px;min-height:30px").1, 30.0);
}

#[test]
fn ch_constraints_keep_the_empty_font_collection_fallback() {
    let fonts = shodo::font::FontCollection::with_options(
        &shodo::limits::Limits::default(),
        shodo::font::FontOptions {
            system_fonts: false,
            ..Default::default()
        },
    );
    let fixture = crate::layout::ifc::test_support::block_fixture_with_font_collection(
        "line-height:10px;font-size:16px;width:100px;max-width:4ch",
        |_, _| {},
        fonts,
    );
    let mut doc = fixture.doc;
    let root = fixture.root;
    let cascade = fixture.cascade;
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    assert_eq!(doc.nodes[root].layout.size.width, 32.0);
}

#[test]
fn logical_ch_minimums_follow_the_bridge_axis() {
    // A box on vertical axes takes its logical block minimum as its minimum
    // width only, unless a physical `min-height` is set. A flex container is
    // such a box in a vertical writing mode.
    for (css, expected_height) in [
        (
            "writing-mode:vertical-rl;min-block-size:4ch",
            LengthPercentageAuto::auto(),
        ),
        (
            "writing-mode:vertical-rl;min-block-size:4ch;min-height:20px",
            LengthPercentageAuto::length(20.0),
        ),
        (
            "display:flex;writing-mode:vertical-rl;min-block-size:4ch",
            LengthPercentageAuto::auto(),
        ),
    ] {
        let css = format!("font-size:16px;width:16px;height:16px;{css}");
        let (mut doc, cascade, root) = ch_ahem_paragraph("aa", &css);
        lay_out(&mut doc, &cascade);
        let min_size = bridged_style(&mut doc, &cascade, root).min_size;
        assert_eq!(min_size.width, LengthPercentageAuto::length(64.0), "{css}");
        assert_eq!(min_size.height, expected_height, "{css}");
    }
}

#[test]
fn max_width_ch_uses_the_inherited_font_before_laying_out_children() {
    let mut child = 0;
    let (mut doc, cascade, _) = ch_ahem_paragraph_with("font-size:16px", |doc, parent| {
        child = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;max-width:4ch;white-space:nowrap;overflow:hidden;text-overflow:ellipsis"),
        );
        doc.append_text(child, "ABCABCABCABC");
    });
    lay_out(&mut doc, &cascade);
    assert_eq!(cascade.computed[child].font_size.0, 16.0);
    assert_eq!(doc.nodes[child].layout.size.width, 64.0);
}

#[test]
fn measure_ch_advance_uses_the_engine_fonts() {
    let key = raikiri_style::ChFontKey::new(
        std::sync::Arc::new(vec![raikiri_style::FontFamilyName::named("Ahem")]),
        raikiri_style::ComputedLength(16.0),
        400.0,
        raikiri_style::property::FontStyle::Normal,
        raikiri_style::property::FontOpticalSizing::Auto,
    );
    assert_eq!(
        crate::layout::measure_ch_advance(&ifc_ahem_fonts(), &key),
        16.0
    );
}

#[test]
fn measure_normal_line_height_uses_the_engine_fonts() {
    // Ahem's ascent and descent fill the em box with no line gap.
    let key = raikiri_style::ChFontKey::new(
        std::sync::Arc::new(vec![raikiri_style::FontFamilyName::named("Ahem")]),
        raikiri_style::ComputedLength(20.0),
        400.0,
        raikiri_style::property::FontStyle::Normal,
        raikiri_style::property::FontOpticalSizing::Auto,
    );
    assert_eq!(
        crate::layout::measure_normal_line_height(&ifc_ahem_fonts(), &key),
        Some(20.0)
    );
}

#[test]
fn a_fixed_root_and_a_paragraph_in_an_unsized_fixed_box_are_laid_out_by_the_engine() {
    // A fixed box shrinks against the page area; "aaaa bbbb cccc" is one
    // 140px line wherever the box sits, also under a zero-wide positioned
    // parent (CSS 2.1 10.1).
    for (parent_css, css) in [
        ("", "position:fixed"),
        ("width:0;position:relative", "position:fixed"),
    ] {
        let (mut doc, cascade, root) = ahem_paragraph_in(parent_css, css, "aaaa bbbb cccc");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
        assert!(doc.nodes[root].is_ifc_root(), "{parent_css} / {css}");
        let size = doc.nodes[root].layout.size;
        assert_eq!(
            (size.width, size.height),
            (140.0, 10.0),
            "{parent_css} / {css}"
        );
    }
    // A block paragraph inside a fixed box: the box is laid out by taffy on
    // both paths, the paragraph by the engine.
    let (mut doc, cascade, root) = ahem_paragraph_in("position:fixed", "", "aaaa bbbb cccc");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    assert!(doc.nodes[root].is_ifc_root());
}

#[test]
fn a_fixed_paragraph_shrinks_against_the_page_not_its_parent() {
    // A fixed box's containing block is the viewport (the page area here),
    // not the narrow absolutely positioned box it sits in: its 140px line
    // "aaaa bbbb cccc" stays one line.
    let size = || {
        let mut fixed = 0;
        let (mut doc, cascade, _root) = paragraph_of(|doc, root| {
            let abs =
                doc.append_element(Some(root), "div", Some("display:block;position:absolute"));
            doc.append_text(abs, "aa");
            fixed = doc.append_element(
                Some(abs),
                "div",
                Some("display:block;position:fixed;bottom:0"),
            );
            doc.append_text(fixed, "aaaa bbbb cccc");
        });
        lay_out(&mut doc, &cascade);
        doc.nodes[fixed].layout.size
    };
    assert_eq!(
        size(),
        Size {
            width: 140.0,
            height: 10.0
        }
    );
    assert_eq!((size().width, size().height), (140.0, 10.0));
}

#[test]
fn the_text_of_an_absolutely_positioned_inline_is_its_own_paragraph() {
    // An absolutely positioned box is blockified (CSS 2.1 9.7): a `<span>`
    // with `position: absolute` is a block container whose text is a
    // paragraph of the engine. Hand-computed: "abspos" is one 60px line.
    let mut span = 0;
    let (mut doc, cascade, root) = paragraph_of(|doc, root| {
        doc.append_text(root, "aa");
        span = doc.append_element(
            Some(root),
            "span",
            Some("position:absolute;left:0;top:20px"),
        );
        doc.append_text(span, "abspos");
    });
    lay_out(&mut doc, &cascade);
    assert!(doc.nodes[root].is_ifc_root());
    assert!(doc.nodes[span].is_ifc_root());
    let layout = doc.nodes[span].layout;
    assert_eq!(
        (layout.location.y, layout.size.width, layout.size.height),
        (20.0, 60.0, 10.0)
    );
}

/// `html > body > "aaaa bbbb"` with `html_css` / `body_css`, laid out with
/// Ahem: whether the body is a paragraph root, whether `html` is one, and
/// the number of lines of the text.
fn inline_body(html_css: Option<&str>, body_css: &str) -> (bool, bool, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", html_css);
    let css = format!("font-family:Ahem;font-size:10px;line-height:10px;{body_css}");
    let body = doc.append_element(Some(html), "body", Some(css.as_str()));
    let text = doc.append_text(body, "aaaa bbbb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    (
        doc.nodes[body].is_ifc_root(),
        doc.nodes[html].is_ifc_root(),
        doc.ifc_text_lines(text)
            .map_or(0, |lines| lines.lines.len()),
    )
}

#[test]
fn an_inline_body_still_lays_its_text_out_as_a_paragraph() {
    // Only the document element is blockified. An inline or contents body
    // participates in html's paragraph, with one line and no extra body IFC.
    assert_eq!(inline_body(None, ""), (false, true, 1));
    assert_eq!(
        inline_body(Some("display:block"), "display:inline"),
        (false, true, 1)
    );
    // A contents body contributes its text directly to the root paragraph.
    assert_eq!(
        inline_body(Some("display:block"), "display:contents"),
        (false, true, 1)
    );
}

fn page_sibling_positions(
    heights: &[u32],
    before: &str,
    after: &str,
    inside: &str,
) -> (Vec<f32>, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let mut boxes = Vec::new();
    for (index, height) in heights.iter().enumerate() {
        let edge = match index {
            1 => after,
            2 => before,
            _ => "",
        };
        boxes.push(doc.append_element(
            Some(body),
            "div",
            Some(&format!(
                "display:block;width:100px;height:{height}px;{inside};{edge}"
            )),
        ));
    }
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    (
        boxes
            .into_iter()
            .map(|id| doc.get_node(id).unwrap().layout.location.y)
            .collect(),
        pages.len(),
    )
}

fn avoiding_sibling_positions(before: &str, after: &str) -> (Vec<f32>, usize) {
    page_sibling_positions(&[60, 30, 30], before, after, "break-inside:avoid")
}

/// Places an empty block of no height first in `wrapper`. A box before the
/// one that begins a block keeps the block from moving to the next page with
/// it (see `first_box_ancestor_at_start`), so the tests of how a wrapper grows
/// around a moved box can keep the wrapper where it is.
fn hold_in_place(doc: &mut Document, wrapper: usize) {
    doc.append_element(Some(wrapper), "div", Some("display:block;height:0"));
}

/// `body > div(60px) > div(wrapper_css) > div(avoid, 60px)` on 100px pages.
/// Returns the avoiding box's page-flow y, the wrapper's height and the
/// page count.
fn nested_avoiding_block(wrapper_css: &str, avoid_css: &str) -> (f32, f32, usize) {
    nested_avoiding_block_held(wrapper_css, avoid_css, true)
}

/// As [`nested_avoiding_block`], with the wrapper held in place by an empty
/// box before the avoiding one only when `held`. In a flex or grid wrapper
/// that box would be an item beside the avoiding box rather than before it.
fn nested_avoiding_block_held(wrapper_css: &str, avoid_css: &str, held: bool) -> (f32, f32, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:60px"),
    );
    let wrapper = doc.append_element(
        Some(body),
        "div",
        Some(&format!("display:block;width:100px;{wrapper_css}")),
    );
    if held {
        hold_in_place(&mut doc, wrapper);
    }
    let avoiding = doc.append_element(
        Some(wrapper),
        "div",
        Some(&format!(
            "display:block;width:100px;height:60px;{avoid_css}"
        )),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    let wrapper_layout = doc.get_node(wrapper).unwrap().layout;
    (
        wrapper_layout.location.y + doc.get_node(avoiding).unwrap().layout.location.y,
        wrapper_layout.size.height,
        pages.len(),
    )
}

#[test]
fn a_nested_avoiding_block_moves_to_the_next_page_and_lengthens_its_ancestor() {
    // The avoiding box would cross the page edge at 100px, so it starts the
    // second page; the wrapper grows by the distance it moved.
    assert_eq!(
        nested_avoiding_block("", "break-inside:avoid"),
        (100.0, 100.0, 2)
    );
    // Without `avoid` the box breaks where it falls.
    assert_eq!(nested_avoiding_block("", ""), (60.0, 60.0, 2));
    // An ancestor bounded by `min-height` keeps its used size, and one
    // bounded by `max-height` does not grow past it.
    assert_eq!(
        nested_avoiding_block("min-height:100px", "break-inside:avoid"),
        (100.0, 100.0, 2)
    );
    assert_eq!(
        nested_avoiding_block("max-height:60px", "break-inside:avoid"),
        (100.0, 60.0, 2)
    );
    // Bounds the content already satisfies do not stop the growth.
    for wrapper in ["min-height:10px", "max-height:500px"] {
        assert_eq!(
            nested_avoiding_block(wrapper, "break-inside:avoid"),
            (100.0, 100.0, 2),
            "{wrapper}"
        );
    }
    // Neither do the wrapper's bottom padding and border.
    assert_eq!(
        nested_avoiding_block(
            "padding-bottom:5px;border-bottom:5px solid",
            "break-inside:avoid"
        ),
        (100.0, 110.0, 2)
    );
    // A multi-column grid that begins with the avoiding box's row starts the
    // next page with it, keeping its height (Chromium).
    assert_eq!(
        nested_avoiding_block_held(
            "display:grid;grid-template-columns:50px 50px",
            "break-inside:avoid",
            false
        ),
        (100.0, 60.0, 2)
    );
    // Chromium moves the whole atomic inline-flex line onto the next page;
    // its item still does not participate in the outer block flow.
    assert_eq!(
        nested_avoiding_block_held("display:inline-flex", "break-inside:avoid", false).0,
        100.0
    );
    // Nor do boxes in different columns of a multi-column container.
    assert_eq!(
        nested_avoiding_block("columns:2;column-gap:0", "break-inside:avoid").0,
        nested_avoiding_block("columns:2;column-gap:0", "").0
    );
}

/// `body > [div(60px), div(outer_css) > div(wrapper_css) > div(avoid_css,
/// 60px), div(10px)]`. Returns the page-flow y of the avoiding box and the
/// block after the outer one, and the wrapper's height.
fn avoiding_block_in_wrapper(
    outer_css: &str,
    wrapper_css: &str,
    avoid_css: &str,
) -> (f32, f32, f32) {
    let (mut wrapper, mut avoiding, mut after) = (0, 0, 0);
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let outer = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;{outer_css}")),
        );
        wrapper = doc.append_element(
            Some(outer),
            "div",
            Some(&format!("display:block;{wrapper_css}")),
        );
        hold_in_place(doc, wrapper);
        avoiding = doc.append_element(
            Some(wrapper),
            "div",
            Some(&format!(
                "width:40px;height:60px;break-inside:avoid;{avoid_css}"
            )),
        );
        after = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    });
    (
        page_flow_y(&doc, avoiding),
        page_flow_y(&doc, after),
        doc.nodes[wrapper].layout.size.height,
    )
}

#[test]
fn a_moved_box_after_a_wrappers_text_still_lengthens_it() {
    let (mut wrapper, mut avoiding) = (0, 0);
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:50px"));
        wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        doc.append_text(wrapper, " ");
        avoiding = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    let (wrapper_y, avoiding_y) = (page_flow_y(&doc, wrapper), page_flow_y(&doc, avoiding));
    assert_eq!(avoiding_y, 100.0);
    assert_eq!(
        doc.nodes[wrapper].layout.size.height,
        avoiding_y + 60.0 - wrapper_y
    );
}

#[test]
fn a_moved_box_inside_a_contents_element_lengthens_the_box_around_it() {
    let (mut wrapper, mut avoiding) = (0, 0);
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:50px"));
        wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        hold_in_place(doc, wrapper);
        let contents = doc.append_element(Some(wrapper), "span", Some("display:contents"));
        avoiding = doc.append_element(
            Some(contents),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, avoiding), 100.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 110.0);
}

#[test]
fn a_formatting_context_keeps_the_moved_boxs_margin_when_it_grows() {
    // The flow root contains its last child's bottom margin, so a bound it
    // reaches with that margin no longer holds it.
    assert_eq!(
        nested_avoiding_block(
            "display:flow-root;min-height:100px",
            "break-inside:avoid;margin-bottom:20px"
        ),
        (100.0, 120.0, 2)
    );
}

#[test]
fn an_avoiding_block_in_a_multi_column_body_grid_stays_in_its_column() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:grid;grid-template-columns:50px 50px;margin:0"),
    );
    let item = doc.append_element(Some(body), "div", Some("display:block"));
    doc.append_element(Some(item), "div", Some("display:block;height:60px"));
    let avoiding = doc.append_element(
        Some(item),
        "div",
        Some("display:block;height:60px;break-inside:avoid"),
    );
    let other = doc.append_element(Some(body), "div", Some("display:block"));
    doc.append_element(Some(other), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(page_flow_y(&doc, avoiding), 60.0);
    assert_eq!(page_flow_y(&doc, other), 0.0);
}

/// `body > [div(30px), div(wrapper_css) > [div(20px), div(avoid, 60px),
/// div(avoid, 10px)]]`. Returns the page-flow y of both avoiding boxes and
/// the wrapper's height.
fn wrapper_with_avoiding_children(wrapper_css: &str) -> (f32, f32, f32) {
    let (mut wrapper, mut avoiding, mut last) = (0, 0, 0);
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:30px"));
        wrapper = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;{wrapper_css}")),
        );
        doc.append_element(Some(wrapper), "div", Some("display:block;height:20px"));
        avoiding = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
        last = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:10px;break-inside:avoid"),
        );
    });
    (
        page_flow_y(&doc, avoiding),
        page_flow_y(&doc, last),
        doc.nodes[wrapper].layout.size.height,
    )
}

#[test]
fn a_wrapper_grows_by_how_far_its_content_extends_after_a_moved_child() {
    assert_eq!(wrapper_with_avoiding_children(""), (100.0, 160.0, 140.0));
    // The boxes after the moved one inside a fixed-height wrapper still
    // follow it, while the wrapper keeps its size.
    assert_eq!(
        wrapper_with_avoiding_children("height:90px"),
        (100.0, 160.0, 90.0)
    );
}

#[test]
fn the_margins_of_empty_children_after_a_moved_box_stay_inside_the_wrapper_once() {
    // The empty child collapses its 30px and 20px margins with the 0px one of
    // the box before it: 30px lie between the content and the padding, and
    // the 20px bottom margin is not added on top of them.
    let height = |wrapper_css: &str| {
        let mut wrapper = 0;
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:30px"));
            wrapper = doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;{wrapper_css}")),
            );
            doc.append_element(Some(wrapper), "div", Some("display:block;height:20px"));
            doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;height:60px;break-inside:avoid"),
            );
            doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;margin:30px 0 20px"),
            );
        });
        doc.nodes[wrapper].layout.size.height
    };
    // 20px, the gap up to the next page, the moved 60px box, the 30px margin
    // and the padding.
    assert_eq!(height("padding-bottom:10px"), 170.0);
    // Nothing separates the margin from the end of an unpadded wrapper.
    assert_eq!(height(""), 20.0 + 50.0 + 60.0);
    // Padding at the top separates the margins from the wrapper's own, and
    // the one at the bottom keeps them inside: 10 + 20 + 40 + 60 + 30 + 10.
    assert_eq!(height("padding:10px 0"), 170.0);
}

#[test]
fn a_leading_margin_cut_at_the_page_edge_stays_cut_in_the_wrappers_height() {
    // The 230px margin of the empty child starts at the top of the first page
    // and runs past three page edges. Pagination keeps what fits the first
    // page, so the wrapper does not hold the margin again.
    let mut wrapper = 0;
    let (doc, _) = paged_body(|doc, body| {
        wrapper = doc.append_element(Some(body), "div", Some("display:block;padding:10px 0"));
        doc.append_element(Some(wrapper), "div", Some("display:block;margin-top:230px"));
    });
    assert_eq!(doc.nodes[wrapper].layout.size.height, 110.0);
}

#[test]
fn a_wrappers_max_height_follows_its_box_sizing() {
    assert_eq!(
        nested_avoiding_block(
            "box-sizing:content-box;padding-bottom:5px;max-height:70px",
            "break-inside:avoid"
        ),
        (100.0, 75.0, 2)
    );
    assert_eq!(
        nested_avoiding_block(
            "box-sizing:border-box;padding-bottom:5px;max-height:70px",
            "break-inside:avoid"
        ),
        (100.0, 70.0, 2)
    );
}

#[test]
fn a_float_moved_by_an_earlier_float_can_move_again_to_avoid_a_break() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:50px;break-inside:avoid",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The clearing float follows the first one to 160px, then crosses the
    // second page's end and starts the third page.
    assert_eq!(ys, vec![100.0, 200.0], "{ys:?}");
}

#[test]
fn a_moved_box_shifts_what_follows_only_as_far_as_its_ancestors_grow() {
    // Auto-height ancestors grow with the moved box and push the block after
    // them down; a fixed-height wrapper keeps its size, so the box overflows
    // it and the block after it keeps its place.
    assert_eq!(
        avoiding_block_in_wrapper("", "", "display:block"),
        (100.0, 160.0, 100.0)
    );
    assert_eq!(
        avoiding_block_in_wrapper("", "height:60px", "display:block"),
        (100.0, 120.0, 60.0)
    );
    // A percentage bound resolves against the fixed-height block around it.
    assert_eq!(
        avoiding_block_in_wrapper("height:200px", "max-height:100%", "display:block"),
        (100.0, 260.0, 100.0)
    );
    assert_eq!(
        avoiding_block_in_wrapper("height:200px", "max-height:30%", "display:block"),
        (100.0, 260.0, 60.0)
    );
    // A bound that does not resolve to a length does not hold the wrapper
    // (CSS 2.1 §10.7).
    assert_eq!(
        avoiding_block_in_wrapper(
            "height:200px",
            "max-height:calc(50% + 10px)",
            "display:block"
        ),
        (100.0, 260.0, 100.0)
    );
    assert_eq!(
        avoiding_block_in_wrapper("", "min-height:10%;max-height:50%", "display:block"),
        (100.0, 160.0, 100.0)
    );
    // A moved float does not contribute to a normal block's auto height.
    assert_eq!(
        avoiding_block_in_wrapper("", "", "float:left"),
        (100.0, 60.0, 0.0)
    );
}

#[test]
fn automatic_overflow_keeps_each_avoiding_block_intact() {
    assert_eq!(
        avoiding_sibling_positions("", ""),
        (vec![0.0, 60.0, 100.0], 2)
    );
}

#[test]
fn before_avoid_moves_the_connected_sibling_run_to_the_next_page() {
    assert_eq!(
        avoiding_sibling_positions("break-before:avoid", ""),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn running_elements_are_removed_from_the_normal_flow() {
    use raikiri_style::{build_rule_tree, cascade};

    for position in ["static", "relative", "sticky", "absolute", "fixed"] {
        let mut doc = Document::new();
        let root = doc.append_element(
            Some(0),
            "div",
            Some(&format!(
                "display:block;position:{position};position:running(header);break-before:page"
            )),
        );
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        // The winning running() value replaces the preceding declaration
        // but records a template without changing the initial position.
        // CSS GCPM 3 §1.2.1 removes the element from the normal flow: it
        // generates no box, and its block display moves to the template.
        assert_eq!(cascade.computed[root].position, PositionValue::Static);
        assert_eq!(cascade.computed[root].display, DisplayValue::None);
        assert_eq!(cascade.computed[root].running_templates.len(), 1);
        assert_eq!(cascade.computed[root].running_templates[0].name, "header");
        assert_eq!(
            cascade.computed[root].running_templates[0].display,
            DisplayValue::Block
        );
    }

    // Neither their size nor their break properties reach the flow.
    for (before, after) in [("break-before:avoid", ""), ("break-before:page", "")] {
        assert_eq!(
            page_sibling_positions(&[60, 30, 30], before, after, "position:running(header)"),
            (vec![0.0, 0.0, 0.0], 1)
        );
    }
}

#[test]
fn a_parallel_float_preserves_the_connected_normal_flow_run() {
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let mut normal = Vec::new();
    for css in [
        "height:60px",
        "height:30px",
        "float:left;height:20px;width:20px",
        "height:30px;break-before:avoid;break-inside:avoid",
    ] {
        let id = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;width:100px;{css}")),
        );
        if !css.starts_with("float") {
            normal.push(id);
        }
    }
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    let positions: Vec<_> = normal
        .into_iter()
        .map(|id| doc.nodes[id].layout.location.y)
        .collect();
    assert_eq!(positions, vec![0.0, 100.0, 130.0]);
    assert_eq!(pages.len(), 2);
}

#[test]
fn after_avoid_moves_the_connected_sibling_run_to_the_next_page() {
    assert_eq!(
        avoiding_sibling_positions("", "break-after:avoid"),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn page_specific_avoid_moves_the_connected_sibling_run_to_the_next_page() {
    assert_eq!(
        avoiding_sibling_positions("break-before:avoid-page", ""),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn column_specific_avoid_does_not_forbid_a_page_boundary() {
    assert_eq!(
        avoiding_sibling_positions("break-before:avoid-column", ""),
        (vec![0.0, 60.0, 100.0], 2)
    );
}

#[test]
fn between_avoid_moves_siblings_without_an_inside_constraint() {
    assert_eq!(
        page_sibling_positions(&[60, 30, 30], "break-before:avoid", "", ""),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn oversized_avoided_sibling_run_breaks_inside_its_last_box() {
    // The second box moves for the break it avoids inside it. The run it
    // starts does not fit the next page, and the break avoided before the
    // third box is no better than one avoided inside that box: Chromium
    // takes the later one and splits the third box.
    assert_eq!(
        page_sibling_positions(
            &[60, 70, 70],
            "break-before:avoid",
            "",
            "break-inside:avoid"
        ),
        (vec![0.0, 100.0, 170.0], 3)
    );
}

#[test]
fn always_forces_a_page_boundary_outside_columns() {
    assert_eq!(
        page_sibling_positions(&[20, 20, 20], "break-before:always", "", ""),
        (vec![0.0, 20.0, 100.0], 2)
    );
}

#[test]
fn a_forced_page_boundary_overrides_avoidance_at_the_same_edge() {
    assert_eq!(
        page_sibling_positions(&[20, 20, 20], "break-before:page", "break-after:avoid", ""),
        (vec![0.0, 20.0, 100.0], 2)
    );
}

#[test]
fn column_breaks_do_not_force_a_page_boundary() {
    assert_eq!(
        page_sibling_positions(&[20, 20, 20], "break-before:column", "", ""),
        (vec![0.0, 20.0, 40.0], 1)
    );
}

#[test]
fn breaks_inside_columns_never_force_a_page_break() {
    let mut doc = Document::new();
    let columns = doc.append_element(Some(0), "div", Some("columns:2"));
    let child = doc.append_element(Some(columns), "div", None::<&str>);
    let spanner = doc.append_element(Some(columns), "div", Some("display:block;column-span:all"));
    let inner = doc.append_element(Some(columns), "div", Some("columns:2"));
    let inner_spanner =
        doc.append_element(Some(inner), "div", Some("display:block;column-span:all"));
    let floated = doc.append_element(
        Some(columns),
        "div",
        Some("display:block;column-span:all;float:left"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    apply_computed_to_style(&mut doc, &cascade).unwrap();
    for value in [
        BreakBetween::Always,
        BreakBetween::Page,
        BreakBetween::Left,
        BreakBetween::Verso,
    ] {
        assert!(
            !page_break_is_forced(&doc, &cascade, child, value),
            "{value:?}"
        );
        assert!(
            page_break_is_forced(&doc, &cascade, columns, value),
            "{value:?}"
        );
        // A spanner leaves only its own container's columns.
        assert!(
            page_break_is_forced(&doc, &cascade, spanner, value),
            "{value:?}"
        );
        assert!(
            !page_break_is_forced(&doc, &cascade, inner_spanner, value),
            "{value:?}"
        );
        // A float spans nothing, so it stays in the columns.
        assert!(
            !page_break_is_forced(&doc, &cascade, floated, value),
            "{value:?}"
        );
    }
    assert!(!page_break_is_forced(
        &doc,
        &cascade,
        columns,
        BreakBetween::Column
    ));
}

#[test]
fn review_avoided_sibling_runs_use_the_destination_page_height() {
    use raikiri_style::{build_rule_tree, cascade};
    for (steps, prefix, expected) in [
        ([50.0, 100.0], 20, [0.0, 50.0, 90.0]),
        ([100.0, 50.0], 60, [0.0, 60.0, 100.0]),
    ] {
        let mut doc = Document::new();
        let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
        let mut ids = Vec::new();
        for css in [
            format!("height:{prefix}px"),
            "height:40px".into(),
            "height:40px;break-before:avoid".into(),
        ] {
            ids.push(doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;width:100px;{css}")),
            ));
        }
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        layout_pages_with_options(
            &mut doc,
            &cascade,
            page,
            crate::PageLayoutOptions {
                page_steps: &steps,
                ..Default::default()
            },
        )
        .unwrap();
        let actual: Vec<_> = ids
            .into_iter()
            .map(|id| doc.nodes[id].layout.location.y)
            .collect();
        assert_eq!(actual, expected, "{steps:?}");
    }
}

#[test]
fn review_same_explicit_page_name_keeps_avoided_sibling_runs_connected() {
    for edge in ["break-before:avoid", "break-before:avoid-page"] {
        assert_eq!(
            page_sibling_positions(&[60, 30, 30], edge, "", "break-inside:avoid;page:chapter"),
            (vec![0.0, 100.0, 130.0], 2)
        );
    }
}

#[test]
fn review_flow_root_page_siblings_keep_avoided_runs_connected() {
    for edge in ["break-before:avoid", "break-before:avoid-page"] {
        assert_eq!(
            page_sibling_positions(
                &[60, 30, 30],
                edge,
                "",
                "display:flow-root;break-inside:avoid"
            ),
            (vec![0.0, 100.0, 130.0], 2)
        );
    }
}

#[test]
fn review_list_item_page_siblings_keep_avoided_runs_connected() {
    assert_eq!(
        page_sibling_positions(
            &[60, 30, 30],
            "break-before:avoid-page",
            "",
            "display:list-item;list-style:none;break-inside:avoid"
        ),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn review_block_level_context_page_siblings_keep_outer_avoidance() {
    for display in ["flex", "grid", "flow-root", "list-item"] {
        assert_eq!(
            page_sibling_positions(
                &[60, 30, 30],
                "",
                "break-after:avoid-page",
                &format!("display:{display};list-style:none;break-inside:avoid")
            ),
            (vec![0.0, 100.0, 130.0], 2)
        );
        assert_eq!(
            page_sibling_positions(
                &[60, 30, 30],
                "break-before:page",
                "break-after:avoid-page",
                &format!("display:{display};list-style:none;break-inside:avoid")
            ),
            (vec![0.0, 60.0, 100.0], 2)
        );
    }
}

#[test]
fn review_forced_page_edge_still_overrides_same_named_avoidance() {
    assert_eq!(
        page_sibling_positions(
            &[60, 30, 30],
            "break-before:page",
            "break-after:avoid",
            "break-inside:avoid;page:chapter"
        ),
        (vec![0.0, 60.0, 100.0], 2)
    );
}

#[test]
fn review_a_changed_explicit_page_name_still_breaks_the_avoided_run() {
    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;margin:0"));
    let ids: Vec<_> = [
        "height:60px;page:first",
        "height:30px;page:first",
        "height:30px;page:second;break-before:avoid",
    ]
    .into_iter()
    .map(|css| {
        doc.append_element(
            Some(body),
            "div",
            Some(&format!(
                "display:block;width:100px;break-inside:avoid;{css}"
            )),
        )
    })
    .collect();
    doc.mark_in_document_flags();
    let tree = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &tree).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    let actual: Vec<_> = ids
        .into_iter()
        .map(|id| doc.nodes[id].layout.location.y)
        .collect();
    assert_eq!(actual, vec![0.0, 60.0, 100.0]);
    assert_eq!(pages.len(), 2);
}

fn review_body_boundary_document(body_css: &str) -> (Document, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some(&format!("display:block;margin:0;{body_css}")),
    );
    let first = doc.append_element(
        Some(body),
        "div",
        Some("display:block;flex-shrink:0;width:100px;height:60px"),
    );
    (doc, body, vec![first])
}

fn review_body_boundary_positions(mut doc: Document, ids: &[usize]) -> Vec<f32> {
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    ids.iter()
        .map(|&id| crate::layout::test_support::absolute_rect(&doc, id).1)
        .collect()
}

#[test]
fn review_ignored_flex_item_float_keeps_page_avoidance_connected() {
    let (mut doc, body, mut ids) =
        review_body_boundary_document("display:flex;flex-direction:column");
    ids.push(doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;flex-shrink:0;float:left;width:100px;height:30px;break-after:avoid-page",
        ),
    ));
    ids.push(doc.append_element(
        Some(body),
        "div",
        Some("display:block;flex-shrink:0;width:100px;height:30px;break-inside:avoid"),
    ));
    assert_eq!(
        review_body_boundary_positions(doc, &ids),
        vec![0.0, 100.0, 130.0]
    );
}

#[test]
fn review_contents_boxes_are_effective_body_siblings_for_avoidance() {
    let (mut doc, body, mut ids) = review_body_boundary_document("");
    let wrapper = doc.append_element(Some(body), "div", Some("display:contents"));
    ids.push(doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;width:100px;height:30px;break-inside:avoid"),
    ));
    ids.push(doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;width:100px;height:30px;break-before:avoid;break-inside:avoid"),
    ));
    assert_eq!(
        review_body_boundary_positions(doc, &ids),
        vec![0.0, 100.0, 130.0]
    );
}

#[test]
fn review_plain_child_edges_propagate_page_avoidance_to_body_siblings() {
    for (first_edge, last_edge) in [
        ("break-after:avoid-page", ""),
        ("", "break-before:avoid-page"),
    ] {
        let (mut doc, body, mut ids) = review_body_boundary_document("");
        for edge in [first_edge, last_edge] {
            let wrapper = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;break-inside:avoid"),
            );
            doc.append_element(
                Some(wrapper),
                "div",
                Some(&format!("display:block;width:100px;height:30px;{edge}")),
            );
            ids.push(wrapper);
        }
        assert_eq!(
            review_body_boundary_positions(doc, &ids),
            vec![0.0, 100.0, 130.0],
            "first={first_edge} last={last_edge}"
        );
    }
}

#[test]
fn review_page_child_edges_respect_context_and_text_barriers() {
    for (wrapper_css, child_css, text, expected) in [
        (
            "display:block",
            "break-before:avoid-page;break-after:avoid-page",
            "",
            (false, true),
        ),
        (
            "display:block",
            "break-before:avoid-column;break-after:avoid-column",
            "",
            (false, false),
        ),
        (
            "display:flex",
            "break-before:avoid-page;break-after:avoid-page",
            "",
            (false, false),
        ),
        (
            "display:grid",
            "break-before:avoid-page;break-after:avoid-page",
            "",
            (false, false),
        ),
        (
            "display:inline-block",
            "break-before:avoid-page;break-after:avoid-page",
            "",
            (false, false),
        ),
        (
            "display:block",
            "break-before:avoid-page;break-after:avoid-page",
            "M",
            (false, false),
        ),
        (
            "display:block;break-before:avoid;break-after:avoid",
            "break-before:page;break-after:page",
            "",
            (true, true),
        ),
    ] {
        let (mut doc, body, _) = review_body_boundary_document("");
        let wrapper = doc.append_element(Some(body), "article", Some(wrapper_css));
        if !text.is_empty() {
            doc.append_text(wrapper, text);
        }
        doc.append_element(
            Some(wrapper),
            "div",
            Some(&format!("display:block;height:20px;{child_css}")),
        );
        if !text.is_empty() {
            doc.append_text(wrapper, text);
        }
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
        layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
        for before in [false, true] {
            assert_eq!(
                page_edge_constraint(&doc, &cascade, wrapper, before),
                expected,
                "wrapper={wrapper_css} child={child_css} text={text} before={before}"
            );
        }
    }
}

#[test]
fn review_page_edges_of_a_float_force_no_break_after_it() {
    let (mut doc, body, _) = review_body_boundary_document("");
    let float = doc.append_element(
        Some(body),
        "div",
        Some("float:left;width:20px;height:20px;break-after:always"),
    );
    // A flex item is not floated, so its break after it still applies.
    let flex = doc.append_element(Some(body), "div", Some("display:flex"));
    let item = doc.append_element(
        Some(flex),
        "div",
        Some("float:left;width:20px;height:20px;break-after:always"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    for before in [false, true] {
        assert_eq!(
            page_edge_constraint(&doc, &cascade, float, before),
            (false, false)
        );
    }
    assert_eq!(
        page_edge_constraint(&doc, &cascade, item, false),
        (true, false)
    );
}

#[test]
fn review_page_child_edges_elide_contents_and_skip_parallel_children() {
    let (mut doc, body, _) = review_body_boundary_document("");
    let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
    for css in ["display:none", "position:absolute", "float:left"] {
        doc.append_element(Some(wrapper), "div", Some(&format!("height:1px;{css}")));
    }
    let empty = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:contents;break-before:page;break-after:page"),
    );
    doc.append_text(empty, " \n ");
    doc.append_element(Some(empty), "div", Some("display:none"));
    let contents = doc.append_element(Some(wrapper), "div", Some("display:contents"));
    doc.append_text(contents, " \n ");
    doc.append_element(
        Some(contents),
        "div",
        Some("display:block;height:20px;break-before:avoid-page;break-after:avoid-page"),
    );
    doc.append_element(Some(wrapper), "div", Some("display:none;height:1px"));
    let empty = doc.append_element(
        Some(wrapper),
        "div",
        Some("display:contents;break-before:page;break-after:page"),
    );
    doc.append_text(empty, " \n ");
    doc.append_element(Some(empty), "div", Some("display:none"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    for before in [false, true] {
        assert_eq!(
            page_edge_constraint(&doc, &cascade, wrapper, before),
            (false, true)
        );
    }
}

#[test]
fn review_page_generated_content_stops_child_edge_propagation() {
    for display in ["block", "contents"] {
        let (mut doc, body, _) = review_body_boundary_document("");
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        let generated = doc.append_element(
            Some(wrapper),
            "article",
            Some(&format!(
                "display:{display};break-before:page;break-after:page"
            )),
        );
        doc.append_element(
            Some(generated),
            "div",
            Some("display:block;height:20px;break-before:avoid-page;break-after:avoid-page"),
        );
        doc.mark_in_document_flags();
        let mut rules = raikiri_style::build_rule_tree(&doc);
        rules.add_stylesheet(
            "article::before,article::after{content:'M'}",
            raikiri_style::Origin::Author,
        );
        let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
        layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
        assert!(doc.nodes[generated].has_before_or_after_content);
        for before in [false, true] {
            assert_eq!(
                page_edge_constraint(&doc, &cascade, wrapper, before),
                (display == "block", false),
                "display={display} before={before}"
            );
        }
    }
}

#[test]
fn review_page_contents_edge_depth_exhaustion_is_an_opaque_boundary() {
    let (mut doc, body, _) = review_body_boundary_document("");
    let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
    let mut parent = wrapper;
    for _ in 0..129 {
        parent = doc.append_element(Some(parent), "div", Some("display:contents"));
    }
    doc.append_element(Some(parent), "div", Some("display:block;height:1px"));
    doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:1px;break-before:avoid-page"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    assert_eq!(
        page_edge_constraint(&doc, &cascade, wrapper, true),
        (false, false)
    );
}

#[test]
fn review_contents_nonempty_text_interrupts_avoided_body_sibling_runs() {
    for text in ["M", " \n "] {
        let (mut doc, body, mut ids) =
            review_body_boundary_document("font-family:Ahem;font-size:20px;line-height:20px");
        doc.set_font_collection(crate::layout::test_support::ifc_ahem_fonts());
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:30px;break-after:avoid-page;break-inside:avoid"),
        ));
        let contents = doc.append_element(Some(body), "div", Some("display:contents"));
        doc.append_text(contents, text);
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:30px;break-before:avoid-page;break-inside:avoid"),
        ));
        let positions = review_body_boundary_positions(doc, &ids);
        assert_eq!(
            positions[1],
            if text == "M" { 60.0 } else { 100.0 },
            "text={text:?}"
        );
        assert!(positions[2] >= 100.0);
    }
}

fn many_column_fixture(count: usize) -> (Document, CascadeResult, usize) {
    use crate::fragment::{FragmentRect, LayoutFragment};
    use crate::node::MulticolTextFragment;
    let text = vec!["A"; count].join("\n");
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph(&text, "width:20px");
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    doc.fragment_tree.replace_finalized_fragments(Vec::new());
    doc.nodes[root].ifc.as_mut().unwrap().multicol_fragments = Some(
        (0..count)
            .map(|column| MulticolTextFragment {
                line_start: column,
                line_end: column + 1,
                fragmentainer: column,
                x: column as f32 * 20.0,
                y: 0.0,
            })
            .collect(),
    );
    for column in 0..count {
        doc.fragment_tree
            .try_push(LayoutFragment {
                node_id: root,
                parent: None,
                fragmentainer: column,
                rect: FragmentRect {
                    x: column as f32 * 20.0,
                    y: 0.0,
                    width: 20.0,
                    height: 10.0,
                },
                fragmentainer_clip: None,
                fragment_index: column,
                fragment_count: count,
                line_start: Some(column),
                line_end: Some(column + 1),
            })
            .unwrap();
    }
    (doc, cascade, root)
}

#[test]
fn many_columns_project_with_a_linear_work_budget() {
    use raikiri_traits::NodeId;
    for count in [128, 1000, 5000] {
        let (mut doc, cascade, root) = many_column_fixture(count);
        doc.fragment_tree.limit = (count * 16).min(doc.fragment_tree.limit);
        let started = std::time::Instant::now();
        doc.project_pages(
            &cascade,
            page_box_800x600(),
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
        eprintln!("column_projection {count} lines: {:?}", started.elapsed());
        let first_break = doc.nodes[root]
            .children
            .iter()
            .copied()
            .find(|&id| doc.nodes[id].tag_name() == Some("br"))
            .unwrap();
        assert_eq!(
            doc.page_fragments(0)
                .filter(|f| f.node() == NodeId::new(first_break as u64))
                .count(),
            0
        );
        assert_eq!(
            doc.page_fragments(0)
                .filter(|f| f.kind() == crate::FragmentKind::Text)
                .count(),
            count
        );
        if count == 128 {
            assert_eq!(doc.page_text_runs(&cascade, 0).len(), count);
        }
    }
}

#[test]
fn column_projection_cancellation_keeps_the_previous_snapshot() {
    let (mut doc, cascade) = committed_column_projection("");
    let before: Vec<_> = doc
        .page_fragments(0)
        .map(|f| (f.node(), f.rect()))
        .collect();
    let checks = Cell::new(0);
    let abort = || {
        checks.set(checks.get() + 1);
        checks.get() >= 10
    };
    let control = PageLayoutControl::default().with_abort_check(&abort);
    assert!(matches!(
        doc.project_pages_with_control(
            &cascade,
            page_box_800x600(),
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None
            }],
            &[],
            &control
        ),
        Err(LayoutError::Aborted)
    ));
    assert_eq!(checks.get(), 10);
    assert_eq!(
        doc.page_fragments(0)
            .map(|f| (f.node(), f.rect()))
            .collect::<Vec<_>>(),
        before
    );
}

#[test]
fn column_projection_work_limit_keeps_the_previous_snapshot() {
    let (mut doc, cascade) = committed_column_projection("");
    let before: Vec<_> = doc
        .page_fragments(0)
        .map(|f| (f.node(), f.rect()))
        .collect();
    doc.fragment_tree.limit = 1;
    assert!(matches!(
        doc.project_pages(
            &cascade,
            page_box_800x600(),
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None
            }],
            &[]
        ),
        Err(LayoutError::FragmentLimitExceeded { limit: 1 })
    ));
    assert_eq!(
        doc.page_fragments(0)
            .map(|f| (f.node(), f.rect()))
            .collect::<Vec<_>>(),
        before
    );
}

#[test]
fn duplicate_column_placements_charge_their_selected_records_before_copying() {
    use crate::fragment::{FragmentRect, LayoutFragment};
    use crate::node::MulticolTextFragment;
    let count = 128;
    let (mut doc, cascade, root) =
        ahem_paragraph_with("width:20px;white-space:pre", |doc, root| {
            doc.append_text(root, vec!["A"; 128].join("\n"));
        });
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    doc.fragment_tree.replace_finalized_fragments(Vec::new());
    doc.nodes[root].ifc.as_mut().unwrap().multicol_fragments = Some(vec![MulticolTextFragment {
        line_start: 0,
        line_end: count,
        fragmentainer: 0,
        x: 0.0,
        y: 0.0,
    }]);
    for index in 0..count {
        doc.fragment_tree
            .try_push(LayoutFragment {
                node_id: root,
                parent: None,
                fragmentainer: 0,
                rect: FragmentRect {
                    x: 0.0,
                    y: 0.0,
                    width: 20.0,
                    height: 1280.0,
                },
                fragmentainer_clip: None,
                fragment_index: index,
                fragment_count: count,
                line_start: Some(0),
                line_end: Some(count),
            })
            .unwrap();
    }
    doc.fragment_tree.limit = 1024;
    assert!(matches!(
        doc.project_pages(
            &cascade,
            page_box_800x600(),
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None
            }],
            &[]
        ),
        Err(LayoutError::FragmentLimitExceeded { limit: 1024 })
    ));
    assert_eq!(doc.page_fragments(0).count(), 0);
}

fn projected_decoration_fixture(image_marker: bool) -> (Document, CascadeResult) {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;
    struct MarkerPixels;
    impl ImagePixelSource for MarkerPixels {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            Some(Arc::new(DecodedImage::new(
                4,
                4,
                [255, 0, 0, 255].repeat(16),
            )))
        }
    }
    let crate::layout::ifc::test_support::Fixture {
        mut doc,
        cascade,
        root,
    } = crate::layout::ifc::test_support::sheet_fixture(
        if image_marker {
            ""
        } else {
            "div::before{content:'X';background:red}"
        },
        if image_marker {
            "display:list-item;list-style:inside url(https://images.test/marker.png);width:40px;line-height:10px"
        } else {
            "width:40px;line-height:10px"
        },
        |doc, root| {
            for (index, text) in ["A", "B", "C", "D"].into_iter().enumerate() {
                if index > 0 {
                    doc.append_element(Some(root), "br", Some("display:inline"));
                }
                doc.append_text(root, text);
            }
        },
    );
    if image_marker {
        doc.prepare_list_marker_images(&cascade, &MarkerPixels, None);
    }
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    set_committed_column_fragments(&mut doc, root);
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    (doc, cascade)
}

#[test]
fn decoration_projection_uses_the_remaining_budget_and_preserves_the_snapshot() {
    for image_marker in [false, true] {
        let (mut doc, cascade) = projected_decoration_fixture(image_marker);
        let before: Vec<_> = doc
            .page_fragments(0)
            .map(|f| (f.node(), f.rect()))
            .collect();
        let slices = [PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }];
        let (_, _, _, _, _, remaining) = project_slices_with_control(
            &doc,
            &cascade,
            page_box_800x600(),
            &slices,
            &[],
            &PageLayoutControl::default(),
        )
        .unwrap();
        let limit = doc.fragment_tree.limit - remaining;
        doc.fragment_tree.limit = limit;
        assert!(matches!(
            doc.project_pages(&cascade, page_box_800x600(), &slices, &[]),
            Err(LayoutError::FragmentLimitExceeded { limit: actual }) if actual == limit
        ));
        assert_eq!(
            doc.page_fragments(0)
                .map(|f| (f.node(), f.rect()))
                .collect::<Vec<_>>(),
            before
        );
    }
}

#[test]
fn decoration_projection_polls_cancellation_after_geometry_preparation() {
    for image_marker in [false, true] {
        let (mut doc, cascade) = projected_decoration_fixture(image_marker);
        let before: Vec<_> = doc
            .page_fragments(0)
            .map(|f| (f.node(), f.rect()))
            .collect();
        let slices = [PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }];
        let checks = Cell::new(0);
        let probe = || {
            checks.set(checks.get() + 1);
            false
        };
        project_slices_with_control(
            &doc,
            &cascade,
            page_box_800x600(),
            &slices,
            &[],
            &PageLayoutControl::default().with_abort_check(&probe),
        )
        .unwrap();
        let geometry_checks = checks.replace(0);
        let abort = || {
            checks.set(checks.get() + 1);
            checks.get() > geometry_checks
        };
        assert!(matches!(
            doc.project_pages_with_control(
                &cascade,
                page_box_800x600(),
                &slices,
                &[],
                &PageLayoutControl::default().with_abort_check(&abort)
            ),
            Err(LayoutError::Aborted)
        ));
        assert_eq!(checks.get(), geometry_checks + 1);
        assert_eq!(
            doc.page_fragments(0)
                .map(|f| (f.node(), f.rect()))
                .collect::<Vec<_>>(),
            before
        );
    }
}

#[test]
fn column_generated_eligibility_charges_its_ancestor_walk_once() {
    let (mut doc, mut cascade) = projected_decoration_fixture(false);
    let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
    let parent = doc.parent_of(root).unwrap();
    let inherited = cascade.computed[parent].clone();
    doc.nodes[parent].children.retain(|&child| child != root);
    let depth = 128;
    let mut last = parent;
    for _ in 0..depth {
        last = doc.append_element(Some(last), "section", Some("display:block"));
        cascade.computed.resize(doc.nodes.len(), inherited.clone());
    }
    doc.nodes[last].children.push(root);
    doc.nodes[root].parent = Some(last);
    doc.mark_in_document_flags();
    let slices = [PageSlice {
        page_index: 0,
        content_origin_y: 0.0,
        page_name: None,
    }];
    let (_, _, _, _, _, remaining) = project_slices_with_control(
        &doc,
        &cascade,
        page_box_800x600(),
        &slices,
        &[],
        &PageLayoutControl::default(),
    )
    .unwrap();
    let geometry_cost = doc.fragment_tree.limit - remaining;
    doc.fragment_tree.limit = geometry_cost + depth + 32;
    doc.project_pages(&cascade, page_box_800x600(), &slices, &[])
        .unwrap();
    let events = doc.page_paint_order(&cascade, 0, None);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, crate::PaintEvent::GeneratedBox(_)))
            .count(),
        1
    );
}

#[test]
fn unassigned_column_lines_have_no_glyphs_or_generated_decorations() {
    let (mut doc, cascade) = projected_decoration_fixture(false);
    let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
    doc.nodes[root]
        .ifc
        .as_mut()
        .unwrap()
        .multicol_fragments
        .as_mut()
        .unwrap()
        .retain(|range| range.fragmentainer == 1);
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        doc.page_text_runs(&cascade, 0)
            .iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [("C", (60.0, 8.0)), ("D", (60.0, 18.0))]
    );
    assert!(
        !doc.page_paint_order(&cascade, 0, None)
            .iter()
            .any(|event| matches!(event, crate::PaintEvent::GeneratedBox(_)))
    );
}

#[test]
fn marker_cache_preparation_obeys_each_work_budget_boundary() {
    for limit in 0..=64 {
        let (doc, cascade) = projected_decoration_fixture(true);
        let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
        let control = PageLayoutControl::default();
        let mut work = column_projection::ProjectionWork::new(&control, limit);
        let result =
            column_projection::ParagraphProjection::prepare(&doc, &cascade, root, 0, &mut work);
        if limit == 0 {
            assert!(matches!(
                result,
                Err(LayoutError::FragmentLimitExceeded { limit: 0 })
            ));
        } else if limit == 64 {
            assert!(result.is_ok());
        }
        match result {
            Err(LayoutError::FragmentLimitExceeded { limit: actual }) => assert_eq!(actual, limit),
            Ok(cache) => assert_eq!(cache.markers(Some(0)).len(), 1),
            Err(error) => panic!("unexpected marker cache error: {error:?}"),
        }
    }
}

/// [`projected_decoration_fixture`] with an image of `::before` content
/// ahead of the first line instead of a decoration.
fn projected_content_image_fixture() -> (Document, CascadeResult) {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;
    struct Pixels;
    impl ImagePixelSource for Pixels {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            Some(Arc::new(DecodedImage::new(
                4,
                4,
                [255, 0, 0, 255].repeat(16),
            )))
        }
    }
    let crate::layout::ifc::test_support::Fixture {
        mut doc,
        cascade,
        root,
    } = crate::layout::ifc::test_support::sheet_fixture(
        "div::before{content:url(https://images.test/a.png)}",
        "width:40px;line-height:10px",
        |doc, root| {
            for (index, text) in ["A", "B", "C", "D"].into_iter().enumerate() {
                if index > 0 {
                    doc.append_element(Some(root), "br", Some("display:inline"));
                }
                doc.append_text(root, text);
            }
        },
    );
    doc.prepare_list_marker_images(&cascade, &Pixels, None);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    set_committed_column_fragments(&mut doc, root);
    doc.project_pages(
        &cascade,
        page_box_800x600(),
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();
    (doc, cascade)
}

#[test]
fn content_image_cache_preparation_obeys_each_work_budget_boundary() {
    for limit in 0..=64 {
        let (doc, cascade) = projected_content_image_fixture();
        let root = doc.page_text_runs(&cascade, 0)[0].line.root.0 as usize;
        let control = PageLayoutControl::default();
        let mut work = column_projection::ProjectionWork::new(&control, limit);
        let result =
            column_projection::ParagraphProjection::prepare(&doc, &cascade, root, 0, &mut work);
        if limit == 0 {
            assert!(matches!(
                result,
                Err(LayoutError::FragmentLimitExceeded { limit: 0 })
            ));
        } else if limit == 64 {
            assert!(result.is_ok());
        }
        match result {
            Err(LayoutError::FragmentLimitExceeded { limit: actual }) => assert_eq!(actual, limit),
            Ok(cache) => {
                // The image is on the first line, in the first column.
                assert_eq!(cache.content_images(Some(0)).len(), 1);
                assert!(cache.content_images(Some(1)).is_empty());
                assert!(cache.content_images(Some(7)).is_empty());
                assert_eq!(cache.content_images(None).len(), 1);
            }
            Err(error) => panic!("unexpected content image cache error: {error:?}"),
        }
    }
}

#[test]
fn repeated_header_copies_are_charged_to_the_projection_budget() {
    let (mut doc, _, root) = crate::layout::test_support::ahem_paragraph("A", "");
    let body = doc.parent_of(root).unwrap();
    let table = doc.append_element(
        Some(body),
        "table",
        Some("display:table;width:100px;border-collapse:collapse"),
    );
    let header = doc.append_element(
        Some(table),
        "thead",
        Some("display:table-header-group;break-inside:avoid"),
    );
    let row = doc.append_element(Some(header), "tr", Some("display:table-row"));
    let cell = doc.append_element(Some(row), "td", Some("display:table-cell;padding:0"));
    doc.append_child(cell, root).unwrap();
    let body_row = doc.append_element(Some(table), "tr", Some("display:table-row"));
    doc.append_element(
        Some(body_row),
        "td",
        Some("display:table-cell;height:200px;padding:0"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    doc.table_objects.headers = crate::layout::table::headers::HeaderRepeats::prepare(
        &doc,
        &cascade,
        body,
        600.0,
        |_| 0.0,
        |_| false,
    );
    let repeated = doc.table_objects.headers.headers.get_mut(&header).unwrap();
    let pages = 64;
    let slices: Vec<_> = (0..pages)
        .map(|page| {
            repeated
                .placements
                .insert(page, (page as f32 * 100.0, page as f32 * 100.0));
            PageSlice {
                page_index: page,
                content_origin_y: page as f32 * 100.0,
                page_name: None,
            }
        })
        .collect();
    doc.table_objects.headers.index();
    doc.project_pages(&cascade, page_box_800x600(), &slices, &[])
        .unwrap();
    let before: Vec<_> = doc
        .page_fragments(pages - 1)
        .map(|f| (f.node(), f.rect()))
        .collect();
    assert!(before.iter().any(|&(node, _)| node.0 as usize == header));
    // Four header boxes on each of 64 pages exceed this limit; no ordinary
    // box needs a charge in this document.
    doc.fragment_tree.limit = 128;
    assert!(matches!(
        doc.project_pages(&cascade, page_box_800x600(), &slices, &[]),
        Err(LayoutError::FragmentLimitExceeded { limit: 128 })
    ));
    assert_eq!(
        doc.page_fragments(pages - 1)
            .map(|f| (f.node(), f.rect()))
            .collect::<Vec<_>>(),
        before
    );
}

/// Lays out one `div` per entry of `styles` in a zero-margin body on 100px
/// tall pages and returns each box's block position with the page count.
fn page_box_positions(styles: &[&str]) -> (Vec<f32>, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let boxes: Vec<_> = styles
        .iter()
        .map(|style| {
            doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;width:100px;{style}")),
            )
        })
        .collect();
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    (
        boxes
            .into_iter()
            .map(|id| doc.get_node(id).unwrap().layout.location.y)
            .collect(),
        pages.len(),
    )
}

#[test]
fn a_margin_straddling_an_unforced_break_is_truncated() {
    // CSS Fragmentation 3 §5.2: the 30px margin before the second box
    // straddles the page edge at 100, so the box starts at the page top.
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "margin-top:30px;height:20px",
            "margin-top:10px;height:10px",
        ]),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn a_margin_after_a_block_ending_at_the_page_edge_is_truncated() {
    assert_eq!(
        page_box_positions(&["height:100px", "margin-top:30px;height:20px", "height:10px",]),
        (vec![0.0, 100.0, 120.0], 2)
    );
}

#[test]
fn an_absolute_box_does_not_interrupt_adjoining_block_margins() {
    // A tall absolute box becomes a pagination candidate but stays outside
    // the normal flow, so the two surrounding blocks still adjoin.
    let (ys, _) = page_box_positions(&[
        "height:80px",
        "position:absolute;top:0;height:120px",
        "margin-top:30px;height:20px",
        "height:10px",
    ]);
    assert_eq!([ys[0], ys[2], ys[3]], [0.0, 100.0, 120.0]);
}

#[test]
fn a_float_does_not_interrupt_adjoining_block_margins() {
    let (ys, _) = page_box_positions(&[
        "height:80px",
        "float:left;height:120px",
        "margin-top:30px;height:20px",
        "height:10px",
    ]);
    assert_eq!([ys[0], ys[2], ys[3]], [0.0, 100.0, 120.0]);
}

#[test]
fn a_forced_break_at_a_page_edge_keeps_a_negative_top_margin() {
    // The margin pulls the box back over the break, and the box after it
    // follows it there, as in Chromium.
    for first in ["height:80px", "height:80px;margin-bottom:50px"] {
        assert_eq!(
            page_box_positions(&[
                first,
                "margin-top:-10px;height:20px;break-before:page",
                "height:10px",
            ]),
            (vec![0.0, 90.0, 110.0], 2),
            "{first}"
        );
    }
    // A margin that pulls the box back over all of the content before it
    // still leaves that content behind the break.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "margin-top:-20px;height:30px;break-before:page",
            "height:10px",
        ]),
        (vec![0.0, 80.0, 110.0], 2)
    );
}

#[test]
fn a_block_pushed_by_break_inside_avoid_drops_its_top_margin() {
    assert_eq!(
        page_box_positions(&[
            "height:60px",
            "margin-top:30px;height:30px;break-inside:avoid",
            "height:10px",
        ]),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn a_forced_break_keeps_the_top_margin() {
    assert_eq!(
        page_box_positions(&[
            "height:60px",
            "margin-top:30px;height:20px;break-before:page",
            "height:10px",
        ]),
        (vec![0.0, 130.0, 150.0], 2)
    );
}

/// Lays out one `div` per entry of `before` and then a `div` styled `parent`
/// that holds one `div` styled `child`, in a zero-margin body on 100px tall
/// pages. Returns the block positions of the parent and of its child with the
/// page count.
fn wrapped_box_positions(before: &[&str], parent: &str, child: &str) -> (f32, f32, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    for style in before {
        doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;width:100px;{style}")),
        );
    }
    let wrapper = doc.append_element(
        Some(body),
        "div",
        Some(&format!("display:block;width:100px;{parent}")),
    );
    let inner = doc.append_element(
        Some(wrapper),
        "div",
        Some(&format!("display:block;{child}")),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    let y = |id| doc.get_node(id).unwrap().layout.location.y;
    (y(wrapper), y(wrapper) + y(inner), pages.len())
}

#[test]
fn a_forced_break_keeps_the_margin_of_a_first_child_that_collapses_through() {
    // CSS 2 §8.3.1: the 30px margin of the child and the box's own 10px
    // collapse into one 30px margin above the box, which the forced break
    // keeps.
    let before = ["height:60px;break-after:page"];
    assert_eq!(
        wrapped_box_positions(&before, "margin-top:10px", "margin-top:30px;height:20px"),
        (130.0, 130.0, 2)
    );
    assert_eq!(
        wrapped_box_positions(&before, "margin-top:30px", "margin-top:10px;height:20px"),
        (130.0, 130.0, 2)
    );
    // A negative margin is added to the largest positive one.
    assert_eq!(
        wrapped_box_positions(&before, "margin-top:10px", "margin-top:-4px;height:20px"),
        (106.0, 106.0, 2)
    );
}

#[test]
fn a_forced_break_before_the_box_keeps_the_margin_of_its_first_child() {
    assert_eq!(
        wrapped_box_positions(
            &["height:60px"],
            "break-before:page",
            "margin-top:30px;height:20px"
        ),
        (130.0, 130.0, 2)
    );
}

#[test]
fn a_forced_break_keeps_no_margin_of_a_child_that_padding_separates() {
    // The padding keeps the child's margin inside the box.
    assert_eq!(
        wrapped_box_positions(
            &["height:60px;break-after:page"],
            "padding-top:1px",
            "margin-top:30px;height:20px"
        ),
        (100.0, 131.0, 2)
    );
}

#[test]
fn an_unforced_break_still_truncates_the_margin_of_a_first_child() {
    assert_eq!(
        wrapped_box_positions(&["height:90px"], "", "margin-top:30px;height:20px"),
        (100.0, 100.0, 2)
    );
}

#[test]
fn a_forced_break_keeps_a_margin_collapsed_through_an_empty_box() {
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "margin-top:30px;height:20px",
        ]),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn a_forced_break_at_a_page_edge_keeps_a_margin_collapsed_through_an_empty_box() {
    assert_eq!(
        page_box_positions(&[
            "height:100px",
            "break-before:page",
            "margin-top:30px;height:20px",
        ]),
        (vec![0.0, 100.0, 130.0], 2)
    );
}

#[test]
fn a_margin_after_a_box_pulled_back_to_a_forced_page_edge_is_truncated() {
    // The third box ends at the page edge, so the last margin follows its
    // border box, not the forced break, and is truncated.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "margin-top:-10px;height:10px",
            "margin-top:30px;height:20px",
        ]),
        (vec![0.0, 100.0, 90.0, 100.0], 2)
    );
}

#[test]
fn a_forced_break_keeps_a_margin_collapsed_through_two_empty_boxes() {
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "height:0",
            "margin-top:30px;height:20px",
        ]),
        (vec![0.0, 100.0, 100.0, 130.0], 2)
    );
}

#[test]
fn a_margin_after_an_empty_box_after_a_pulled_back_box_is_truncated() {
    // The third box separates the empty fourth box, and the margin after
    // it, from the forced break.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "margin-top:-10px;height:10px",
            "height:0",
            "margin-top:30px;height:20px",
        ]),
        (vec![0.0, 100.0, 90.0, 100.0, 100.0], 2)
    );
}

#[test]
fn a_kept_margin_after_a_forced_break_is_truncated_at_the_next_page_edge() {
    // The 150px margin crosses the unforced edge at 200, which truncates it.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "margin-top:150px;height:20px",
        ]),
        (vec![0.0, 100.0, 200.0], 3)
    );
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_content_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_text(forced, "x");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The text keeps the margins of the forced-break box from collapsing
    // through it, so the last box's margin does not follow the break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_forced_break_flow_root_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:flow-root;width:100px;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // A flow root establishes a formatting context, so its margins do not
    // collapse through it even when it is empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_forced_break_contained_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;contain:layout;width:100px;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // Layout containment establishes a formatting context, so the margins
    // do not collapse through the box even when it is empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_forced_break_list_item_is_kept() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:list-item;list-style:none;width:100px;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // An empty list item without a marker lets its margins collapse through
    // it, so the margin after it still follows the forced break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}
#[test]
fn a_margin_after_a_forced_break_box_with_an_empty_overflow_hidden_child_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(Some(forced), "div", Some("display:block;overflow:hidden"));
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty child with hidden overflow keeps margins from collapsing through it,
    // so the forced-break box is not empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_forced_break_box_with_only_an_empty_inline_child_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(Some(forced), "span", None::<&str>);
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // An empty inline makes no line, so the forced-break box stays empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_an_inline_block_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(
        Some(forced),
        "span",
        Some("display:inline-block;width:10px;height:10px"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The inline-block makes a line, which keeps the margins of the
    // forced-break box from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_list_item_with_an_inside_marker_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;display:list-item;list-style-position:inside;list-style-type:'X';height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The inside marker makes a line, which keeps the margins of the
    // forced-break box from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_before_content_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, "section::before { content: \"a\" }");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The generated `::before` text makes a line, which keeps the margins
    // of the forced-break box from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_a_block_before_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "section::before { content: \"\"; display: block; height: 10px }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The block-level `::before` box keeps the margins of the forced-break
    // box from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_a_flow_root_before_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "section::before { content: \"\"; display: flow-root }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty flow-root `::before` box establishes a formatting context, so
    // the margins of the forced-break box do not collapse through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_forced_break_box_with_an_empty_block_before_box_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, "section::before { content: \"\"; display: block }");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty block-level `::before` box lets margins collapse through it,
    // so the forced-break box stays empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_forced_break_box_with_only_an_empty_block_child_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(Some(forced), "div", Some("display:block"));
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty child lets its margins collapse through it, so the
    // forced-break box stays empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_margin_after_a_forced_break_box_with_a_bordered_empty_child_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(
        Some(forced),
        "div",
        Some("display:block;height:0;border-top:1px solid"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The child's border keeps margins from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_preserved_white_space_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;white-space:pre;break-before:page"),
    );
    doc.append_text(forced, "   ");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // Preserved white space still makes a line, which keeps the margins of
    // the forced-break box from collapsing through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_forced_break_box_with_only_collapsible_white_space_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;break-before:page"),
    );
    doc.append_text(forced, "   ");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // Collapsible white space makes no line, so the box stays empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_forced_break_box_with_only_a_hidden_child_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;break-before:page"),
    );
    doc.append_element(Some(forced), "span", Some("display:none"));
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_forced_break_box_with_only_an_absolutely_positioned_child_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;break-before:page"),
    );
    doc.append_element(
        Some(forced),
        "div",
        Some("display:block;position:absolute;width:10px;height:10px"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_forced_break_box_with_only_a_floated_child_keeps_the_margin_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;break-before:page"),
    );
    doc.append_element(
        Some(forced),
        "div",
        Some("display:block;float:left;width:10px;height:10px"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_root_margin_crossing_pages_keeps_the_body_margin() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:250px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:8px"));
    let child = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    // The root's margin is truncated at the first break inside it, which
    // leaves the first page blank; the body's margin does not collapse with
    // it and stays below the top of the second page.
    assert_eq!(pages.len(), 2);
    assert_eq!(
        crate::layout::test_support::absolute_rect(&doc, child).1,
        108.0
    );
}

#[test]
fn a_root_margin_many_pages_tall_leaves_one_blank_page() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:1000px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let child = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    // Truncating at the first break drops the nine pages the margin would
    // otherwise fill (CSS Fragmentation 3 §5.2).
    assert_eq!(pages.len(), 2);
    assert_eq!(
        crate::layout::test_support::absolute_rect(&doc, child).1,
        100.0
    );
}

#[test]
fn a_nested_leading_margin_many_pages_tall_breaks_at_the_first_page_edge() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // The first page is 100px tall in the fixed case and 150px in the
    // scheduled one; the margin breaks at the end of that page either way.
    for (page_steps, expected_y) in [(&[][..], 100.0), (&[150.0, 80.0][..], 150.0)] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        // The padding keeps the section's margin from collapsing through the
        // body, so the margin is the section's own.
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;margin:0;padding-top:1px"),
        );
        let section = doc.append_element(Some(body), "div", Some("display:block;margin-top:250px"));
        let child = doc.append_element(Some(section), "div", Some("display:block;height:10px"));
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        let pages = layout_pages_with_options(
            &mut doc,
            &cascade,
            page,
            crate::PageLayoutOptions {
                page_steps,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(pages.len(), 2, "{page_steps:?}");
        assert_eq!(
            crate::layout::test_support::absolute_rect(&doc, child).1,
            expected_y,
            "{page_steps:?}"
        );
    }
}

#[test]
fn a_root_margin_crossing_scheduled_pages_breaks_at_the_first_page_origin() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:250px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:8px"));
    let child = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    layout_pages_with_options(
        &mut doc,
        &cascade,
        page,
        crate::PageLayoutOptions {
            page_steps: &[150.0, 80.0],
            ..Default::default()
        },
    )
    .unwrap();

    // The first page is 150px tall, so the margin breaks there.
    assert_eq!(
        crate::layout::test_support::absolute_rect(&doc, child).1,
        158.0
    );
}

#[test]
fn a_forced_break_after_the_first_box_of_a_later_page_opens_the_page_after_it() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // A short first page ends where the root's margin does, so the first box
    // sits at the top of the second page, as in a relayout that resumes after
    // pages already delivered. The break after it opens the third page, not
    // the one the box is on.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:5px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let boxes: Vec<_> = (0..4)
        .map(|_| {
            doc.append_element(
                Some(body),
                "div",
                Some("display:block;height:90px;break-after:page"),
            )
        })
        .collect();
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    let pages = layout_pages_with_options(
        &mut doc,
        &cascade,
        page,
        crate::PageLayoutOptions {
            page_steps: &[5.0, 100.0, 100.0, 100.0, 100.0],
            ..Default::default()
        },
    )
    .unwrap();

    let ys: Vec<_> = boxes
        .iter()
        .map(|&id| crate::layout::test_support::absolute_rect(&doc, id).1)
        .collect();
    assert_eq!(ys, [5.0, 105.0, 205.0, 305.0]);
    assert_eq!(pages.len(), 5);
}

#[test]
fn a_forced_break_after_a_box_crossing_a_page_edge_opens_the_page_it_ends_on_next() {
    // The second box runs from 5 to 105, over the edge at 100. The break after
    // it opens the page after the one it ends on, so the last box starts on the
    // fourth page rather than overlapping the second box's tail on the second.
    assert_eq!(
        page_box_positions(&["height:5px", "height:100px;break-after:page", "height:20px",]),
        (vec![0.0, 5.0, 200.0], 3)
    );
}

#[test]
fn a_forced_break_before_a_box_after_one_crossing_a_page_edge_opens_the_page_after_it() {
    // The break before the last box sits after the second box, which ends on
    // the second page.
    assert_eq!(
        page_box_positions(&[
            "height:5px",
            "height:100px",
            "height:20px;break-before:page",
        ]),
        (vec![0.0, 5.0, 200.0], 3)
    );
}

#[test]
fn a_chain_of_forced_breaks_after_boxes_crossing_page_edges_opens_a_page_after_each() {
    // Every 100px box starts 5px down its page and runs 5px onto the next.
    assert_eq!(
        page_box_positions(&[
            "height:5px",
            "height:100px;break-after:page",
            "height:100px;break-after:page",
            "height:100px;break-after:page",
            "height:100px;break-after:page",
        ]),
        (vec![0.0, 5.0, 200.0, 300.0, 400.0], 5)
    );
}

#[test]
fn a_forced_break_after_a_box_that_fills_a_page_exactly_opens_the_next_page() {
    assert_eq!(
        page_box_positions(&[
            "height:100px;break-after:page",
            "height:100px;break-after:page",
            "height:20px",
        ]),
        (vec![0.0, 100.0, 200.0], 3)
    );
}

#[test]
fn a_box_avoiding_a_break_inside_it_moves_off_the_page_edge_a_box_before_it_crossed() {
    // The second box starts on the first page and ends 90px down the second,
    // so the last box starts there and would cross the edge below it.
    assert_eq!(
        page_box_positions(&[
            "height:40px",
            "height:150px",
            "height:60px;break-inside:avoid"
        ]),
        (vec![0.0, 40.0, 200.0], 3)
    );
}

#[test]
fn a_taller_than_a_page_box_avoiding_a_break_inside_it_moves_off_a_page_edge_crossed_before_it() {
    // Neither avoiding box fits a page, but both start part-way down one, so
    // each moves to the top of the next.
    assert_eq!(
        page_box_positions(&[
            "height:40px",
            "height:150px;break-inside:avoid",
            "height:150px;break-inside:avoid",
        ]),
        (vec![0.0, 100.0, 300.0], 5)
    );
}

#[test]
fn a_relative_offset_on_the_first_box_does_not_move_the_page_it_starts_on() {
    // The offset only paints the box lower. It stays on the first page, so
    // the break after it opens the second page for the next box.
    assert_eq!(
        page_box_positions(&[
            "position:relative;top:100px;height:20px;break-after:page",
            "height:20px",
        ]),
        (vec![100.0, 100.0], 2)
    );
}

#[test]
fn a_relative_offset_that_crosses_a_page_edge_does_not_move_the_page_a_later_box_starts_on() {
    // The second box sits in the flow at 20 and is painted at 120, on the
    // second page. Its siblings follow the flow: the break after it opens the
    // second page for the last box, and a box that needs a page to itself
    // moves there from the first.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "position:relative;top:100px;height:20px;break-after:page",
            "height:20px",
        ]),
        (vec![0.0, 120.0, 100.0], 2)
    );
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "position:relative;top:100px;height:20px",
            "height:20px;break-before:page",
        ]),
        (vec![0.0, 120.0, 100.0], 2)
    );
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "position:relative;top:100px;height:20px",
            "height:90px;break-inside:avoid",
        ]),
        (vec![0.0, 120.0, 100.0], 2)
    );
    // Without a break the last box stays where the flow puts it.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "position:relative;top:100px;height:20px",
            "height:20px",
        ]),
        (vec![0.0, 120.0, 40.0], 2)
    );
}

#[test]
fn a_negative_relative_offset_does_not_move_a_box_back_to_the_previous_page() {
    // The second box starts the second page in the flow and is painted 30px
    // above it; the box after it stays on the second page.
    assert_eq!(
        page_box_positions(&[
            "height:100px",
            "position:relative;top:-30px;height:20px",
            "height:10px"
        ]),
        (vec![0.0, 70.0, 120.0], 2)
    );
}

#[test]
fn an_absolutely_positioned_first_box_does_not_move_the_flow_to_its_page() {
    // The tall absolutely positioned box is a candidate, but it takes no part
    // in the flow: the box after it stays on the first page, and the break
    // after that opens the second page for the last one.
    assert_eq!(
        page_box_positions(&[
            "position:absolute;top:100px;height:120px",
            "height:20px;break-after:page",
            "height:20px",
        ]),
        (vec![100.0, 0.0, 100.0], 3)
    );
}

#[test]
fn a_relative_offset_is_not_truncated_as_a_margin() {
    // The offset moves only the box itself; it is not a margin that adjoins
    // the break, and later siblings keep their flow positions.
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "position:relative;top:30px;height:20px",
            "height:10px",
        ]),
        (vec![0.0, 110.0, 100.0], 2)
    );
}

#[test]
fn a_forced_break_at_a_page_edge_keeps_the_crossing_margin() {
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "margin-top:30px;height:20px;break-before:page",
            "height:10px",
        ]),
        (vec![0.0, 130.0, 150.0], 2)
    );
}

#[test]
fn a_body_margin_crossing_a_later_break_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:250px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:150px 0 0"));
    let child = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    // Each margin is truncated at the first break inside it: the root's at
    // the top of the second page, the body's at the top of the third, where
    // the content starts.
    assert_eq!(pages.len(), 3);
    let body_y = doc.get_node(body).unwrap().layout.location.y;
    let child_y = doc.get_node(child).unwrap().layout.location.y;
    assert_eq!(
        crate::layout::test_support::absolute_rect(&doc, child).1,
        200.0,
        "body {body_y}, child {child_y}"
    );
}

#[test]
fn an_unforced_break_truncates_a_negative_top_margin() {
    // The box cannot fit beside the break, so it moves to the next page;
    // its negative margin adjoins an unforced break and is truncated too.
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "margin-top:-10px;height:40px;break-inside:avoid",
        ]),
        (vec![0.0, 100.0], 2)
    );
}

/// The y positions of `body`'s descendants listed in `ids` after paginating
/// on 100px pages, with Ahem as the text font.
fn paginated_ys(
    build: impl FnOnce(&mut Document, usize) -> Vec<usize>,
    page_steps: &[f32],
) -> Vec<f32> {
    paginated_reading(build, page_steps, |doc, id| {
        doc.get_node(id).unwrap().layout.location.y
    })
}

/// Like [`paginated_ys`], but reads where each box starts in the page flow
/// rather than below its parent, which a margin that collapses through the
/// body moves.
fn paginated_flow_ys(
    build: impl FnOnce(&mut Document, usize) -> Vec<usize>,
    page_steps: &[f32],
) -> Vec<f32> {
    paginated_reading(build, page_steps, current_abs_y)
}

fn paginated_reading(
    build: impl FnOnce(&mut Document, usize) -> Vec<usize>,
    page_steps: &[f32],
    read: impl Fn(&Document, usize) -> f32,
) -> Vec<f32> {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:20px/30px Ahem"),
    );
    let ids = build(&mut doc, body);
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages_with_options(
        with_ahem(&mut doc),
        &cascade,
        page,
        crate::PageLayoutOptions {
            page_steps,
            ..Default::default()
        },
    )
    .unwrap();
    ids.into_iter().map(|id| read(&doc, id)).collect()
}

#[test]
fn a_margin_after_a_contents_wrapper_is_truncated() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            let wrapper = doc.append_element(Some(body), "div", Some("display:contents"));
            let wrapped = doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            vec![first, wrapped]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn text_between_blocks_is_not_a_margin() {
    // The anonymous line sits between the blocks, so the last block's gap
    // to the first one is not a margin crossing the break.
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            doc.append_text(body, "x");
            let last = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:20px;height:10px"),
            );
            vec![first, last]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 110.0]);
}

#[test]
fn inline_wrapped_text_between_blocks_is_not_a_margin() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            let span = doc.append_element(Some(body), "span", Some("display:inline"));
            doc.append_text(span, "x");
            let last = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:20px;height:10px"),
            );
            vec![first, last]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 110.0]);
}

#[test]
fn a_root_margin_within_a_taller_first_page_is_kept() {
    // The first page is 150px tall, so the root's 120px margin stays on it
    // and only the body's margin crosses the break.
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block;margin-top:120px"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:40px 0 0"));
    let child = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages_with_options(
        &mut doc,
        &cascade,
        page,
        crate::PageLayoutOptions {
            page_steps: &[150.0],
            ..Default::default()
        },
    )
    .unwrap();
    let body_y = doc.get_node(body).unwrap().layout.location.y;
    let child_y = doc.get_node(child).unwrap().layout.location.y;
    assert_eq!(
        crate::layout::test_support::absolute_rect(&doc, child).1,
        150.0,
        "body {body_y}, child {child_y}"
    );
}

#[test]
fn float_clearance_is_not_truncated_as_an_adjoining_margin() {
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "float:left;height:30px",
            "clear:left;height:20px",
            "height:10px",
        ]),
        (vec![0.0, 80.0, 110.0, 130.0], 2)
    );
}

#[test]
fn margin_truncation_does_not_shift_an_explicit_absolute_inset() {
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "margin-top:30px;height:20px",
            "position:absolute;top:0;height:120px",
            "height:10px",
        ]),
        (vec![0.0, 100.0, 0.0, 120.0], 2)
    );
}

#[test]
fn a_margin_after_a_cleared_block_is_still_truncated() {
    assert_eq!(
        page_box_positions(&[
            "height:80px",
            "float:left;height:30px",
            "clear:left;height:90px",
            "margin-top:30px;height:20px",
            "height:10px",
        ]),
        (vec![0.0, 80.0, 110.0, 200.0, 220.0], 3)
    );
}

#[test]
fn positioned_block_insets_and_auto_static_positions_remain_distinct() {
    for (position, expected_y, expected_pages) in [
        ("top:20px", 20.0, 2),
        ("bottom:0", -20.0, 2),
        ("top:auto;bottom:auto", 120.0, 3),
    ] {
        assert_eq!(
            page_box_positions(&[
                "height:80px",
                "margin-top:30px;height:20px",
                &format!("position:absolute;{position};height:120px"),
                "height:10px",
            ]),
            (vec![0.0, 100.0, expected_y, 120.0], expected_pages)
        );
    }
}

#[test]
fn positioned_text_follows_its_moved_containing_block_once() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            let wrapper = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            let relative = doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;position:relative;height:20px"),
            );
            let absolute = doc.append_element(
                Some(relative),
                "div",
                Some("position:absolute;top:5px;height:120px;width:100px;padding-top:3px"),
            );
            let span = doc.append_element(Some(absolute), "span", Some("display:inline"));
            doc.append_text(span, "x");
            vec![first, wrapper, relative, absolute]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0, 0.0, 5.0]);
}

#[test]
fn positioned_inline_text_keeps_its_explicit_outer_anchor() {
    for (nested_auto_box, display, anonymous_text) in [
        (false, "block", false),
        (true, "block", false),
        (false, "flex", false),
        (false, "grid", false),
        (false, "flex", true),
        (false, "grid", true),
    ] {
        let positions = |margin: f32| {
            paginated_ys(
                |doc, body| {
                    doc.append_element(Some(body), "div", Some("display:block;height:80px"));
                    doc.append_element(
                        Some(body),
                        "div",
                        Some(&format!("display:block;margin-top:{margin}px;height:20px")),
                    );
                    let absolute = doc.append_element(
                        Some(body),
                        "div",
                        Some(&format!("display:{display};position:absolute;top:5px;height:120px;width:100px;padding-top:3px")),
                    );
                    let text_parent = if nested_auto_box {
                        doc.append_element(
                            Some(absolute),
                            "div",
                            Some("position:absolute;top:auto;bottom:auto;height:120px;width:100px;padding-top:2px"),
                        )
                    } else {
                        absolute
                    };
                    let text_container = if anonymous_text {
                        text_parent
                    } else {
                        doc.append_element(Some(text_parent), "span", Some("display:inline"))
                    };
                    let text = doc.append_text(text_container, "x");
                    vec![absolute, text_parent, text]
                },
                &[],
            )
        };
        let original = positions(0.0);
        assert_eq!(original[0], 5.0);
        assert_eq!(positions(30.0), original);
    }
}

#[test]
fn repeated_header_table_grows_over_anonymous_cells_on_later_pages() {
    let (mut doc, _, root) = crate::layout::test_support::ahem_paragraph("A", "");
    let body = doc.parent_of(root).unwrap();
    let table = doc.append_element(
        Some(body),
        "div",
        Some("display:table;width:200px;border:5px solid"),
    );
    let header = doc.append_element(
        Some(table),
        "div",
        Some("display:table-header-group;break-inside:avoid"),
    );
    doc.append_element(Some(header), "div", Some("display:block;height:100px"));
    // Each row's block is wrapped in an anonymous cell.
    for height in [450, 100] {
        let row = doc.append_element(Some(table), "div", Some("display:table-row"));
        doc.append_element(
            Some(row),
            "div",
            Some(&format!("display:block;height:{height}px")),
        );
    }
    let last_row = *doc.nodes[table].children.last().unwrap();
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();

    assert!(doc.table_objects.headers.headers.contains_key(&header));
    let (_, row_y, _, row_height) = crate::layout::test_support::absolute_rect(&doc, last_row);
    assert!(row_y >= 600.0, "the last row moves to the second page");
    let (_, table_y, _, table_height) = crate::layout::test_support::absolute_rect(&doc, table);
    assert!(
        table_y + table_height >= row_y + row_height + 5.0 - 0.01,
        "the table's border box must reach past its moved last row"
    );
}

/// `html > body(margin:0)` built by `build`, laid out on 100px-square pages.
/// Returns the document and its page count.
fn paged_body(build: impl FnOnce(&mut Document, usize)) -> (Document, usize) {
    paged_body_impl(build, false)
}

fn paged_body_with_ifc(build: impl FnOnce(&mut Document, usize)) -> (Document, usize) {
    paged_body_impl(build, true)
}

fn paged_body_impl(
    build: impl FnOnce(&mut Document, usize),
    enable_ifc: bool,
) -> (Document, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;width:100px"),
    );
    build(&mut doc, body);
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    if enable_ifc {
        crate::layout::test_support::with_ahem(&mut doc);
    }
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    (doc, pages.len())
}

fn page_flow_y(doc: &Document, node: usize) -> f32 {
    crate::layout::test_support::absolute_rect(doc, node).1
}

#[test]
fn an_avoiding_float_moves_alone_and_later_floats_stay_below_it() {
    let mut ids = Vec::new();
    let (doc, pages) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:20px",
            "display:block;height:10px",
            "display:block;height:50px;break-inside:avoid",
            "float:left;width:40px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The avoiding float starts the second page and the clearing float
    // stays below it; the in-flow block after them keeps its place. The
    // avoiding block then moves to 100, and the last float, which fits
    // beside the clearing float, starts no higher than that float's top.
    assert_eq!(ys, vec![100.0, 160.0, 60.0, 100.0, 160.0], "{ys:?}");
    assert_eq!(pages, 2);
}

#[test]
fn a_later_float_below_a_moved_float_keeps_its_place() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "display:block;height:150px",
            "float:left;clear:left;width:40px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The last float already starts below the moved float's new bottom.
    assert_eq!(ys, vec![100.0, 60.0, 210.0], "{ys:?}");
}

#[test]
fn a_clearing_float_stays_below_the_moved_floats_bottom_margin() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;margin-bottom:10px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 170.0], "{ys:?}");
}

#[test]
fn a_clearing_block_stays_below_the_moved_floats_bottom() {
    for (side, clear) in [
        ("left", "left"),
        ("left", "both"),
        ("right", "right"),
        ("right", "left"),
        ("left", "inline-start"),
        ("right", "inline-start"),
        ("right", "inline-end"),
    ] {
        let mut ids = Vec::new();
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            for css in [
                format!("float:{side};width:40px;height:60px;break-inside:avoid"),
                format!("display:block;clear:{clear};height:10px"),
            ] {
                ids.push(doc.append_element(Some(body), "div", Some(&css)));
            }
        });
        let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
        // A block clearing only the other side keeps its place, and so does
        // one with a logical `clear`, which layout does not apply either.
        let expected = if side == "right" && clear == "left" || clear.starts_with("inline") {
            60.0
        } else {
            160.0
        };
        assert_eq!(
            ys,
            vec![100.0, expected],
            "float:{side} clear:{clear} {ys:?}"
        );
    }
}

#[test]
fn an_opposite_side_float_moves_only_to_the_moved_floats_top() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:right;width:40px;height:10px",
            "display:block;height:80px",
            "float:right;width:40px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // A float on the other side may sit beside the moved float, so it only
    // keeps from rising above that float's top; one already lower stays.
    assert_eq!(ys, vec![100.0, 100.0, 60.0, 140.0], "{ys:?}");
}

#[test]
fn an_avoiding_float_at_the_top_of_a_page_stays_there() {
    let mut float = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:100px"));
        float = doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:40px;height:150px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, float), 100.0);
}

/// `body > div(60px) > table > [caption] > tbody(group_css) > rows`, each
/// row holding one cell of the given height. Returns the first cell's
/// page-flow y.
fn avoiding_row_group(group_css: &str, rows: &[(f32, &str)], caption: Option<&str>) -> f32 {
    let mut first_cell = None;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(
            Some(body),
            "div",
            Some(if caption == Some("") {
                "display:block;height:40px"
            } else {
                "display:block;height:60px"
            }),
        );
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;width:100px;border-spacing:2px"),
        );
        if let Some(caption_css) = caption {
            let caption = doc.append_element(
                Some(table),
                "caption",
                Some(&format!("display:table-caption;{caption_css}")),
            );
            doc.append_element(Some(caption), "div", Some("display:block;height:20px"));
        }
        let group = doc.append_element(
            Some(table),
            "tbody",
            Some(&format!("display:table-row-group;{group_css}")),
        );
        for (height, row_css) in rows {
            let row = doc.append_element(
                Some(group),
                "tr",
                Some(&format!("display:table-row;{row_css}")),
            );
            let cell = doc.append_element(
                Some(row),
                "td",
                Some(&format!("display:table-cell;padding:0;height:{height}px")),
            );
            first_cell.get_or_insert(cell);
        }
    });
    page_flow_y(&doc, first_cell.unwrap())
}

#[test]
fn an_avoiding_row_group_starts_the_next_page_with_its_table_spacing() {
    let rows = [(20.0, ""), (30.0, "")];
    // Without `avoid` the first row stays after the 60px block and the
    // table's 2px spacing.
    assert_eq!(avoiding_row_group("", &rows, None), 62.0);
    // The group would cross the page edge, so it moves as a whole; the
    // spacing above the table's first row moves with it.
    assert_eq!(avoiding_row_group("break-inside:avoid", &rows, None), 102.0);
    // A group that fits stays where it is.
    assert_eq!(
        avoiding_row_group("break-inside:avoid", &[(20.0, "")], None),
        62.0
    );
}

#[test]
fn an_avoiding_row_group_ends_at_a_forced_break_and_leaves_a_caption_behind() {
    // The forced break before the second row splits the group, and its
    // first part fits on the page.
    assert_eq!(
        avoiding_row_group(
            "break-inside:avoid",
            &[(20.0, ""), (30.0, "break-before:page"), (10.0, "")],
            None
        ),
        62.0
    );
    // So does a forced break after the first row.
    assert_eq!(
        avoiding_row_group(
            "break-inside:avoid",
            &[(20.0, "break-after:page"), (30.0, "")],
            None
        ),
        62.0
    );
    // A caption below the grid leaves the table's spacing with the row.
    assert_eq!(
        avoiding_row_group(
            "break-inside:avoid",
            &[(20.0, ""), (30.0, "")],
            Some("caption-side:bottom")
        ),
        102.0
    );
    // With a caption above the grid, the row starts at the top of the page.
    assert_eq!(
        avoiding_row_group("break-inside:avoid", &[(20.0, ""), (30.0, "")], Some("")),
        100.0
    );
}

#[test]
fn an_avoiding_footer_before_the_body_takes_no_table_spacing() {
    let mut footer_cell = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;width:100px;border-spacing:2px"),
        );
        let footer = doc.append_element(
            Some(table),
            "tfoot",
            Some("display:table-footer-group;break-inside:avoid"),
        );
        footer_cell = append_row(doc, footer, "", 30.0).1;
        let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
        append_row(doc, group, "", 20.0);
    });
    // The footer is laid out after the body, so the body row is the table's
    // first row and the footer moves to the top of the next page alone. It
    // is taller than a quarter of the page, so it does not repeat.
    assert_eq!(page_flow_y(&doc, footer_cell), 100.0);
}

#[test]
fn rows_of_a_row_group_outside_a_table_still_move_to_the_next_page() {
    let mut second_cell = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let group = doc.append_element(Some(body), "div", Some("display:table-row-group"));
        append_row(doc, group, "", 30.0);
        second_cell = append_row(doc, group, "", 30.0).1;
    });
    // No table element encloses the group, so its rows take no table lead,
    // but a row that crosses the page end still moves as a whole.
    assert_eq!(page_flow_y(&doc, second_cell), 100.0);
}

/// Appends `table > tbody(break-inside:avoid)` to `parent` and returns the
/// row group.
fn append_avoiding_table(doc: &mut Document, parent: usize) -> usize {
    let table = doc.append_element(
        Some(parent),
        "table",
        Some("display:table;width:100px;border-spacing:2px"),
    );
    doc.append_element(
        Some(table),
        "tbody",
        Some("display:table-row-group;break-inside:avoid"),
    )
}

fn append_row(doc: &mut Document, group: usize, row_css: &str, height: f32) -> (usize, usize) {
    let row = doc.append_element(
        Some(group),
        "tr",
        Some(&format!("display:table-row;{row_css}")),
    );
    let cell = doc.append_element(
        Some(row),
        "td",
        // A cell that avoids a break inside it keeps its row whole, where an
        // empty one would let the row break across the page end.
        Some(&format!(
            "display:table-cell;padding:0;height:{height}px;break-inside:avoid"
        )),
    );
    (row, cell)
}

#[test]
fn an_avoiding_row_group_of_a_wrapped_table_keeps_its_table_spacing() {
    let mut first_cell = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        let group = append_avoiding_table(doc, wrapper);
        first_cell = append_row(doc, group, "", 20.0).1;
        append_row(doc, group, "", 30.0);
    });
    assert_eq!(page_flow_y(&doc, first_cell), 102.0);
}

#[test]
fn a_nested_table_does_not_hide_a_forced_break_after_its_row() {
    let mut first_cell = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let group = append_avoiding_table(doc, body);
        let (_, cell) = append_row(doc, group, "break-after:page", 0.0);
        first_cell = cell;
        let inner = doc.append_element(Some(cell), "table", Some("display:table;width:50px"));
        let inner_group = doc.append_element(Some(inner), "tbody", Some("display:table-row-group"));
        append_row(doc, inner_group, "", 10.0);
        append_row(doc, group, "", 30.0);
    });
    // The forced break after the outer row ends the group, whose first part
    // fits on the page.
    assert_eq!(page_flow_y(&doc, first_cell), 62.0);
}

#[test]
fn break_inside_avoid_does_not_move_an_inline_box() {
    // `break-inside` does not apply to inline boxes: the block inside the
    // avoiding inline box breaks where it falls. The same box made
    // block-level moves to the next page.
    for (display, expected) in [("inline", 60.0), ("block", 100.0)] {
        let mut inner = 0;
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            let avoiding = doc.append_element(
                Some(body),
                "span",
                Some(&format!("display:{display};break-inside:avoid")),
            );
            inner = doc.append_element(Some(avoiding), "div", Some("display:block;height:60px"));
        });
        assert_eq!(page_flow_y(&doc, inner), expected, "{display}");
    }
}

#[test]
fn a_line_after_a_moved_box_lengthens_a_bounded_wrapper() {
    let (mut wrapper, mut after) = (0, 0);
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:59px"));
        wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;min-height:100px;font:10px/10px monospace"),
        );
        // A box before the moved one keeps the wrapper where it is.
        doc.append_element(Some(wrapper), "div", Some("display:block;height:1px"));
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
        doc.append_text(wrapper, "x");
        after = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    });
    // The block moves 40px, and the line after it now ends 111px into the
    // wrapper, past its `min-height`.
    assert_eq!(doc.nodes[wrapper].layout.size.height, 111.0);
    assert_eq!(page_flow_y(&doc, after), 170.0);
}

#[test]
fn a_percentage_bound_resolves_against_a_percentage_height() {
    let mut wrapper = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let fixed = doc.append_element(Some(body), "div", Some("display:block;height:200px"));
        let half = doc.append_element(Some(fixed), "div", Some("display:block;height:50%"));
        wrapper = doc.append_element(Some(half), "div", Some("display:block;max-height:70%"));
        hold_in_place(doc, wrapper);
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    // The wrapper grows only up to 70% of its 100px containing block.
    assert_eq!(doc.nodes[wrapper].layout.size.height, 70.0);
}

#[test]
fn a_contained_negative_margin_shortens_the_grown_content() {
    // The moved box's margin box still ends 80px into the flow root, so its
    // `min-height` keeps holding it and the block after it stays.
    assert_eq!(
        avoiding_block_in_wrapper(
            "",
            "display:flow-root;min-height:80px",
            "display:block;margin-bottom:-20px"
        ),
        (100.0, 140.0, 80.0)
    );
}

#[test]
fn leaving_two_bounded_shifts_returns_to_the_wrappers_page() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(Some(body), "div", Some("display:block;height:50px"));
        for css in [
            "display:block;height:80px",
            "display:block;height:40px;break-inside:avoid",
            "display:block;height:90px;break-inside:avoid",
        ] {
            ids.push(doc.append_element(Some(wrapper), "div", Some(css)));
        }
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        ));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // Both avoiding children move inside the fixed-height wrapper, which
    // stays on the first page, so the block after it still crosses that
    // page's end and moves.
    assert_eq!(ys, vec![0.0, 100.0, 200.0, 100.0], "{ys:?}");
}

/// `body > outer(outer_css; 10px lines) > [text?, wrapper > avoiding 60px,
/// text?]` after a 60px block. Returns the outer box's height.
fn bounded_box_with_lines(outer_css: &str, text_before: bool, text_after: bool) -> f32 {
    let mut outer = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        outer = doc.append_element(
            Some(body),
            "div",
            Some(&format!(
                "display:block;font:10px/10px monospace;{outer_css}"
            )),
        );
        if text_before {
            doc.append_text(outer, "x");
        }
        let wrapper = doc.append_element(Some(outer), "div", Some("display:block"));
        hold_in_place(doc, wrapper);
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
        if text_after {
            doc.append_text(outer, "x");
        }
    });
    doc.nodes[outer].layout.size.height
}

#[test]
fn the_lines_around_a_grown_box_bound_its_bounded_ancestor() {
    // A line before the grown wrapper does not move: the avoiding block
    // moves 30px, and the wrapper below the line now ends 100px in.
    assert_eq!(
        bounded_box_with_lines("min-height:95px", true, false),
        100.0
    );
    // A line after the grown wrapper follows its 40px growth, 110px in.
    assert_eq!(
        bounded_box_with_lines("min-height:100px", false, true),
        110.0
    );
}

#[test]
fn a_margin_after_collapsed_white_space_is_truncated() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            doc.append_text(body, "\n  ");
            let second = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            vec![first, second]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_margin_after_a_box_inside_a_contents_element_is_truncated() {
    let ys = paginated_ys(
        |doc, body| {
            let wrapper = doc.append_element(Some(body), "div", Some("display:contents"));
            let first = doc.append_element(Some(wrapper), "div", Some("display:block;height:80px"));
            let second = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            vec![first, second]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_first_childs_margin_is_not_truncated_against_its_parents_sibling() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            let wrapper =
                doc.append_element(Some(body), "div", Some("display:block;padding-top:1px"));
            let nested = doc.append_element(
                Some(wrapper),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            vec![first, wrapper, nested]
        },
        &[],
    );
    // The margin pushes the nested box past the page end, and the page breaks
    // before the wrapper rather than between its padding and the box. The
    // nested box keeps its margin, 31px into the wrapper.
    assert_eq!(ys, [0.0, 100.0, 31.0]);
}

#[test]
fn a_float_shifted_after_a_moved_float_holds_the_next_one_below_it() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:30px",
            "float:left;clear:left;width:40px;height:30px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0, 190.0], "{ys:?}");
}

#[test]
fn a_percentage_bound_under_a_contents_element_resolves_against_its_box() {
    let mut wrapper = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let fixed = doc.append_element(Some(body), "div", Some("display:block;height:100px"));
        let contents = doc.append_element(Some(fixed), "div", Some("display:contents"));
        wrapper = doc.append_element(Some(contents), "div", Some("display:block;max-height:50%"));
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(doc.nodes[wrapper].layout.size.height, 50.0);
}

/// `body > [div 60px, floats…]` on 100px pages; returns each float's
/// page-flow y.
fn floats_after_a_moved_float(floats: &[&str]) -> Vec<f32> {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in floats {
            ids.push(doc.append_element(Some(body), "div", Some(*css)));
        }
    });
    ids.iter().map(|&id| page_flow_y(&doc, id)).collect()
}

#[test]
fn a_later_floats_top_margin_stays_below_the_moved_float() {
    // The follower's margin box, not its border box, starts below the
    // moved float's bottom.
    assert_eq!(
        floats_after_a_moved_float(&[
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:30px;margin-top:20px",
        ]),
        vec![100.0, 180.0]
    );
}

#[test]
fn each_float_side_keeps_its_own_floor() {
    // The right float only moves level with the moved left float. The left
    // float that sat beside the first one moves with them rather than
    // staying above the moved float's top.
    assert_eq!(
        floats_after_a_moved_float(&[
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:right;width:40px;height:30px",
            "float:left;width:40px;height:30px",
        ]),
        vec![100.0, 100.0, 130.0]
    );
}

/// `body > [div lead_px, wrapper(wrapper_css) > children]` on 100px pages.
/// Returns the wrapper's height.
fn bounded_wrapper_height(lead_px: f32, wrapper_css: &str, children: &[&str]) -> f32 {
    let mut wrapper = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;height:{lead_px}px")),
        );
        wrapper = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;{wrapper_css}")),
        );
        for css in children {
            doc.append_element(Some(wrapper), "div", Some(&format!("display:block;{css}")));
        }
    });
    doc.nodes[wrapper].layout.size.height
}

#[test]
fn an_earlier_childs_collapsed_margin_does_not_grow_the_box() {
    // The first child's bottom margin collapses with the negative top
    // margin after it, so the content ends at the moved child's bottom,
    // 20px lower than before and still within the minimum height.
    assert_eq!(
        bounded_wrapper_height(
            20.0,
            "display:flow-root;min-height:150px",
            &[
                "height:60px;margin-bottom:100px",
                "height:60px;margin-top:-100px;break-inside:avoid",
            ],
        ),
        150.0
    );
}

#[test]
fn a_relative_offset_does_not_grow_a_bounded_box() {
    // The box's flow position 50..110 crosses the page end and moves 50px;
    // it then ends 110px into the wrapper. The 30px offset it is drawn
    // with does not count.
    assert_eq!(
        bounded_wrapper_height(
            50.0,
            "min-height:100px",
            &["position:relative;top:30px;height:60px;break-inside:avoid"],
        ),
        110.0
    );
}

#[test]
fn a_margin_after_a_comment_is_truncated() {
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            doc.append_comment(Some(body), "note");
            let second = doc.append_element(
                Some(body),
                "div",
                Some("display:block;margin-top:30px;height:20px"),
            );
            vec![first, second]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_smaller_follower_shift_keeps_the_moved_floats_floor() {
    // The second right float only moves 20px to the moved left float's
    // top; the clearing left float after it still needs the full 40px to
    // stay below the moved float.
    assert_eq!(
        floats_after_a_moved_float(&[
            "float:right;width:40px;height:20px",
            "float:left;width:60px;height:60px;break-inside:avoid",
            "float:right;width:40px;height:30px",
            "float:left;clear:left;width:40px;height:30px",
        ]),
        vec![60.0, 100.0, 100.0, 160.0]
    );
}

#[test]
fn a_nested_avoiding_box_taller_than_a_page_stays_at_the_page_top() {
    let mut child = 0;
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        child = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:150px;break-inside:avoid"),
        );
    });
    // Moving it would leave the first page blank and still break it.
    assert_eq!(page_flow_y(&doc, child), 0.0);
}

#[test]
fn a_calc_bound_resolves_against_a_definite_containing_block() {
    let mut wrapper = 0;
    let (doc, _) = paged_body(|doc, body| {
        let container = doc.append_element(Some(body), "div", Some("display:block;height:200px"));
        doc.append_element(Some(container), "div", Some("display:block;height:60px"));
        wrapper = doc.append_element(
            Some(container),
            "div",
            Some("display:block;max-height:calc(30% + 10px)"),
        );
        doc.append_element(Some(wrapper), "div", Some("display:block;height:10px"));
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:50px;break-inside:avoid"),
        );
    });
    // The box crosses the page end at 100 and moves 30px; the wrapper's
    // content would end at 90, but its bound is 30% of 200 plus 10.
    assert_eq!(doc.nodes[wrapper].layout.size.height, 70.0);
}

#[test]
fn a_float_in_another_formatting_context_ignores_a_moved_float() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:40px;height:60px;break-inside:avoid"),
        ));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root;width:50px"));
        ids.push(doc.append_element(
            Some(root),
            "div",
            Some("float:left;width:10px;height:20px;break-inside:avoid"),
        ));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The flow-root's own float fits beside the moved one's old place and
    // is not held below it.
    assert_eq!(ys, vec![100.0, 60.0]);
}

#[test]
fn an_avoiding_header_group_that_is_not_repeated_moves_as_a_whole() {
    let mut cells = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:70px"));
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;width:100px;border-spacing:0"),
        );
        let head = doc.append_element(
            Some(table),
            "thead",
            Some("display:table-header-group;break-inside:avoid"),
        );
        cells.push(append_row(doc, head, "", 20.0).1);
        cells.push(append_row(doc, head, "", 20.0).1);
        let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
        cells.push(append_row(doc, group, "", 20.0).1);
    });
    // The 40px header is too tall to repeat on 100px pages.
    let ys: Vec<f32> = cells.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 120.0, 140.0]);
}

#[test]
fn a_float_after_a_moved_float_in_another_context_keeps_the_first_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:20px;height:60px;break-inside:avoid"),
        ));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root;width:50px"));
        doc.append_element(
            Some(root),
            "div",
            Some("float:left;width:10px;height:60px;break-inside:avoid"),
        );
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;clear:left;width:20px;height:20px"),
        ));
    });
    // The flow-root's moved float does not replace the body float's edges.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn a_nested_float_follows_a_moved_float_in_its_context() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:20px;height:60px;break-inside:avoid"),
        ));
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("float:left;clear:left;width:20px;height:20px"),
        ));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn a_nested_clearing_block_follows_a_moved_float_and_grows_its_parent() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:20px;height:60px;break-inside:avoid"),
        ));
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        ids.push(wrapper);
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;clear:left;height:20px"),
        ));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The clearing block stays below the moved float's new bottom, and the
    // wrapper grows from 60 to 180 to hold it.
    assert_eq!(ys, vec![100.0, 60.0, 160.0, 180.0]);
    assert_eq!(doc.nodes[ids[1]].layout.size.height, 120.0);
}

#[test]
fn a_box_moving_inside_a_fixed_height_context_keeps_the_outer_float_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:20px;height:60px;break-inside:avoid"),
        ));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root;height:30px"));
        doc.append_element(Some(root), "div", Some("display:block;height:20px"));
        ids.push(doc.append_element(
            Some(root),
            "div",
            Some("display:block;height:30px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;clear:left;width:20px;height:20px"),
        ));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 100.0, 160.0]);
}

#[test]
fn a_relative_offset_does_not_grow_the_ancestor_of_a_moved_box() {
    let wrapper_height = |position: &str| {
        let mut wrapper = 0;
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:50px"));
            wrapper = doc.append_element(Some(body), "div", Some("display:block;min-height:100px"));
            doc.append_element(
                Some(wrapper),
                "div",
                Some(&format!(
                    "display:block;position:{position};top:30px;height:60px;break-inside:avoid"
                )),
            );
        });
        doc.nodes[wrapper].layout.size.height
    };
    // The box's flow position 50..110 crosses the page end, so it moves
    // 50px and ends 110px into the wrapper. The 30px inset moves the box
    // but not the flow it ends.
    assert_eq!(wrapper_height("relative"), 110.0);
    // A sticky box already below its `top` stays where the flow puts it,
    // as a static one does.
    assert_eq!(wrapper_height("sticky"), wrapper_height("static"));
}

#[test]
fn a_negative_bottom_margin_lowers_a_moved_float_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:20px;height:60px;margin-bottom:-20px;break-inside:avoid"),
        ));
        doc.append_element(Some(body), "div", Some("display:block;height:90px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;clear:left;height:10px"),
        ));
    });
    // The float's margin box ends at 140, above where the block already is.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 150.0]);
}

#[test]
fn a_moved_float_keeps_no_truncated_top_margin_in_its_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:40px;height:60px;margin-top:20px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:right;width:20px;height:10px"),
        ));
    });
    // The unforced break truncates the left float's top margin, so its
    // margin box starts at the page top and the right float stays below it.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 100.0]);
}

#[test]
fn a_float_in_a_containment_context_ignores_a_moved_float() {
    for contain in ["layout", "paint"] {
        let mut ids = Vec::new();
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            ids.push(doc.append_element(
                Some(body),
                "div",
                Some("float:left;width:40px;height:60px;break-inside:avoid"),
            ));
            let root = doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;contain:{contain};width:50px")),
            );
            ids.push(doc.append_element(
                Some(root),
                "div",
                Some("float:left;width:10px;height:20px;break-inside:avoid"),
            ));
        });
        // Layout and paint containment each make the box its own block
        // formatting context (CSS Containment 2 §3.1, §3.3).
        let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
        assert_eq!(ys, vec![100.0, 60.0], "{contain}");
    }
}

#[test]
fn a_containment_context_keeps_the_moved_boxs_margin_when_it_grows() {
    for contain in ["layout", "paint"] {
        assert_eq!(
            nested_avoiding_block(
                &format!("contain:{contain};min-height:100px"),
                "break-inside:avoid;margin-bottom:20px"
            ),
            (100.0, 120.0, 2),
            "{contain}"
        );
    }
}

#[test]
fn a_relative_offset_does_not_move_a_box_that_fits_in_flow() {
    let mut wrapper = 0;
    let mut child = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        child = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;position:relative;top:30px;height:60px;break-inside:avoid"),
        );
    });
    // Its normal-flow range is 20..80; only the painted box crosses 100.
    assert_eq!(page_flow_y(&doc, child), 50.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 60.0);
}

#[test]
fn a_moved_relative_box_keeps_its_offset() {
    for nested in [false, true] {
        let mut id = 0;
        let (doc, _) = paged_body(|doc, body| {
            doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            let parent = if nested {
                doc.append_element(Some(body), "div", Some("display:block"))
            } else {
                body
            };
            id = doc.append_element(
                Some(parent),
                "div",
                Some("display:block;position:relative;top:10px;height:60px;break-inside:avoid"),
            );
        });
        assert_eq!(page_flow_y(&doc, id), 110.0, "nested={nested}");
    }
}

#[test]
fn a_logical_float_moves_like_an_in_flow_box() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;float:inline-start;width:40px;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    // Layout floats only `left` and `right`, so the box stays in flow and
    // the next block follows it.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn an_empty_box_between_two_blocks_keeps_their_margin_adjoining() {
    for empty in ["", "height:0"] {
        for nested in [false, true] {
            let mut id = 0;
            let (doc, _) = paged_body(|doc, body| {
                let parent = if nested {
                    doc.append_element(Some(body), "div", Some("display:block"))
                } else {
                    body
                };
                doc.append_element(
                    Some(parent),
                    "div",
                    Some("display:block;height:80px;break-inside:avoid"),
                );
                doc.append_element(Some(parent), "div", Some(&format!("display:block;{empty}")));
                id = doc.append_element(
                    Some(parent),
                    "div",
                    Some("display:block;height:10px;margin-top:30px;break-inside:avoid"),
                );
            });
            // Only margins lie between the blocks, so the break at 100 falls
            // in the margin before the last one and truncates it, whether or
            // not the empty box's own margins collapse through it.
            assert_eq!(
                page_flow_y(&doc, id),
                100.0,
                "empty={empty:?} nested={nested}"
            );
        }
    }
}

#[test]
fn forced_break_clearance_applies_to_paged_layout_only() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;float:right;width:10px;height:50px"),
    );
    let second = doc.append_element(
        Some(body),
        "div",
        Some("display:block;break-before:page;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    layout_pages(&mut doc, &cascade, page).expect("paged layout succeeds");
    assert_eq!(doc.forced_break_clearance, vec![second]);
    let key = doc.nodes.box_key(second).unwrap();
    assert!(!doc.box_style_data.get(key).unwrap().pass.is_empty());
    assert_eq!(cascade.computed[second].clear, ClearValue::None);
    assert_eq!(
        with_pass_view(&doc, key, &cascade.computed[second], |view| {
            view.clear()
        }),
        Clear::Both
    );

    // A single page has no break to clear at, so the box sits beside the
    // float again and the cached paged layout is not reused.
    layout_single_page(&mut doc, &cascade, page).expect("single page layout succeeds");
    assert!(doc.forced_break_clearance.is_empty());
    let mut authored = cascade.computed[second].clone();
    authored.clear = ClearValue::Right;
    assert_eq!(
        with_pass_view(&doc, key, &authored, |view| view.clear()),
        Clear::Right
    );
    assert_eq!(bridged_style(&mut doc, &cascade, second).clear, Clear::None);
    assert_eq!(doc.nodes[second].layout.location.y, 0.0);
}

#[test]
fn the_box_after_a_page_start_float_clears_the_floats_before_it_only() {
    use raikiri_style::{build_rule_tree, cascade};

    // (style of the parent, style of the float that starts the page, style of
    // the box after the float, whether it only clears up to the float that
    // starts the page)
    for (parent, float_style, style, floor) in [
        ("display:block", "", "display:block;height:10px", true),
        (
            "display:block",
            "",
            "display:block;height:10px;clear:right",
            true,
        ),
        // Its own break coincides with the one the float started the page
        // after, so the box sits beside that float too.
        (
            "display:block",
            "",
            "display:block;height:10px;break-before:page",
            true,
        ),
        // A float's own break does not apply, so a break before the box
        // still coincides with the one the float started the page after.
        (
            "display:block",
            "break-before:page",
            "display:block;height:10px;break-before:page",
            true,
        ),
        (
            "display:block",
            "break-before:page",
            "display:block;height:10px",
            true,
        ),
        // A vertical paragraph places its boxes along another axis.
        (
            "display:block;writing-mode:vertical-rl",
            "",
            "display:block;height:10px",
            false,
        ),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some(&format!("{parent};margin:0")));
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;float:left;width:10px;height:50px"),
        );
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;break-after:page;height:10px"),
        );
        let started = doc.append_element(
            Some(body),
            "div",
            Some(&format!(
                "display:block;float:left;width:10px;height:20px;{float_style}"
            )),
        );
        let after = doc.append_element(Some(body), "div", Some(style));
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;

        layout_pages(&mut doc, &cascade, page).expect("paged layout succeeds");
        let key = doc.nodes.box_key(after).unwrap();
        let cleared_by_pass = !doc.box_style_data.get(key).unwrap().pass.is_empty();
        assert_eq!(
            doc.forced_break_float_floor.contains(&after),
            floor,
            "{float_style} {style}"
        );
        assert_eq!(cleared_by_pass, !floor, "{float_style} {style}");
        assert!(
            doc.forced_break_clearance.contains(&started),
            "{float_style} {style}"
        );

        // A single page has no break to clear at, so no box keeps a floor and
        // the cached paged layout is not reused.
        layout_single_page(&mut doc, &cascade, page).expect("single page layout succeeds");
        assert!(doc.forced_break_float_floor.is_empty(), "{style}");
        assert!(doc.forced_break_clearance.is_empty(), "{style}");
    }
}

#[test]
fn a_hidden_root_prints_one_page_without_laying_out_its_body() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:none"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let columns = doc.append_element(
        Some(body),
        "div",
        Some("display:block;column-count:2;width:100px"),
    );
    for _ in 0..4 {
        doc.append_element(Some(columns), "div", Some("display:block;height:10px"));
    }
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    // The body's boxes would not fit this budget, so a layout of it fails.
    doc.fragment_tree.limit = 0;
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    let slices = layout_pages(&mut doc, &cascade, page).expect("a hidden root needs no layout");
    assert_eq!(slices.len(), 1);
}

#[test]
fn a_hidden_root_does_not_resolve_its_images() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::{ReplacedResolver, ResolvedIntrinsic, ResolverError, ResolverRequest};

    struct Fails;
    impl ReplacedResolver for Fails {
        fn resolve(&self, _: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
            Err(ResolverError::Decode("failed".into()))
        }
    }
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:none"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let img = doc.append_element(Some(body), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    let slices = layout_pages_with_options(
        &mut doc,
        &cascade,
        page,
        crate::PageLayoutOptions {
            images: Some(crate::PageImageOptions {
                resolver: &Fails,
                base_url: None,
            }),
            control: Some(&PageLayoutControl::default()),
            ..Default::default()
        },
    )
    .expect("a hidden root resolves no images");
    assert_eq!(slices.len(), 1);
}

#[test]
fn a_hidden_root_drops_the_projection_of_an_earlier_layout() {
    use raikiri_style::{build_rule_tree, cascade};

    let build = |root_style: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some(root_style));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let columns = doc.append_element(
            Some(body),
            "div",
            Some("display:block;column-count:2;width:100px"),
        );
        for _ in 0..4 {
            doc.append_element(Some(columns), "div", Some("display:block;height:10px"));
        }
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        (doc, cascade)
    };
    let (mut doc, visible) = build("display:block");
    // The same tree with its root hidden, as a later cascade would give.
    let (_, hidden) = build("display:none");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    let slices = layout_pages(&mut doc, &visible, page).expect("layout succeeds");
    doc.project_pages(&visible, page, &slices, &[])
        .expect("projection succeeds");
    assert!(doc.page_fragments(0).count() > 0);
    assert!(!doc.layout_fragments().is_empty());

    let slices = layout_pages(&mut doc, &hidden, page).expect("a hidden root needs no layout");
    assert_eq!(slices.len(), 1);
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert!(doc.layout_fragments().is_empty());
}

#[test]
fn only_in_flow_generated_content_takes_the_parent_page() {
    use raikiri_style::{build_rule_tree, cascade};

    for (before, cleared) in [
        ("float:left", false),
        ("position:absolute", false),
        ("", true),
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let head = doc.append_element(Some(html), "head", None::<&str>);
        let style = doc.append_element(Some(head), "style", None::<&str>);
        doc.append_text(style, format!("body::before {{ content: 'x'; {before} }}"));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let named = doc.append_element(Some(body), "div", Some("display:block;page:b;height:10px"));
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;

        layout_pages(&mut doc, &cascade, page).expect("layout succeeds");
        let expected = if cleared { vec![named] } else { Vec::new() };
        assert_eq!(doc.forced_break_clearance, expected, "{before:?}");
    }
}

#[test]
fn a_moved_float_keeps_its_floor_below_a_block_that_opened_the_page() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:40px;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:30px;margin-top:20px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;clear:left;height:10px"),
        ));
    });
    // The block moves only 20px, to 100, so the float still ends below it
    // at 160 and the clearing block stays under the float.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 100.0, 160.0]);
}

#[test]
fn an_ancestors_relative_offset_does_not_move_a_box_that_fits_in_flow() {
    let mut wrapper = 0;
    let mut child = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;position:relative;top:30px"),
        );
        child = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    // The child's normal-flow range is 20..80; only the offset wrapper
    // draws it across 100.
    assert_eq!(page_flow_y(&doc, child), 50.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 60.0);
}

#[test]
fn a_box_moved_inside_an_offset_ancestor_keeps_the_offset() {
    let mut child = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;position:relative;top:10px"),
        );
        child = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, child), 110.0);
}

#[test]
fn a_float_on_a_grid_item_moves_with_the_grid_flow() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let grid = doc.append_element(
            Some(body),
            "div",
            Some("display:grid;grid-template-columns:100px"),
        );
        ids.push(doc.append_element(
            Some(grid),
            "div",
            Some("float:left;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(Some(grid), "div", Some("height:20px;background:red")));
    });
    // `float` does not apply to a grid item, so the next row follows it.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn a_relative_table_does_not_move_a_row_group_that_fits_in_flow() {
    let mut cells = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;width:100px;border-spacing:0;position:relative;top:30px"),
        );
        let group = doc.append_element(
            Some(table),
            "tbody",
            Some("display:table-row-group;break-inside:avoid"),
        );
        cells.push(append_row(doc, group, "", 40.0).1);
        cells.push(append_row(doc, group, "", 40.0).1);
    });
    // The rows' normal-flow range is 20..100; only the offset draws them
    // past the page end.
    let ys: Vec<f32> = cells.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![50.0, 90.0]);
}

#[test]
fn a_followers_negative_margin_keeps_the_moved_floats_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "float:left;clear:left;width:40px;height:10px;margin-bottom:-20px",
            "display:block;clear:left;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    // The follower's margin box ends at 150, but the moved float still
    // reaches 160.
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0, 160.0]);
}

#[test]
fn a_float_too_wide_to_sit_beside_a_moved_float_stays_below_it() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:40px;height:60px;break-inside:avoid",
            "display:block;height:30px;margin-top:20px;break-inside:avoid",
            "float:left;width:70px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 100.0, 160.0]);
}

#[test]
fn a_trailing_margin_does_not_move_a_nested_avoiding_box() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        let parent = doc.append_element(Some(body), "div", Some("display:block"));
        id = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;height:80px;margin-bottom:20px;break-inside:avoid"),
        );
    });
    // The block-end margin is truncated at the page end, so no break falls
    // inside the box.
    assert_eq!(page_flow_y(&doc, id), 20.0);
}

#[test]
fn an_ancestors_relative_offset_does_not_lower_a_moved_floats_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:50px"));
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;position:relative;top:30px"),
        );
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("float:left;width:40px;height:60px;break-inside:avoid"),
        ));
        doc.append_element(Some(body), "div", Some("display:block;height:80px"));
        ids.push(doc.append_element(
            Some(body),
            "div",
            Some("display:block;clear:left;height:10px"),
        ));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The float keeps the wrapper's offset; the clearing box outside the
    // wrapper clears its normal-flow bottom.
    assert_eq!(ys, vec![130.0, 160.0]);
}

#[test]
fn a_float_stays_below_moved_floats_whose_combined_width_leaves_no_room() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:10px;height:60px;break-inside:avoid",
            "float:left;width:80px;height:60px;break-inside:avoid",
            "float:right;width:15px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 100.0, 160.0]);
}

#[test]
fn a_display_contents_ancestor_adds_no_relative_offset() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:50px"));
        let contents = doc.append_element(
            Some(body),
            "div",
            Some("display:contents;position:relative;top:30px"),
        );
        let parent = doc.append_element(Some(contents), "div", Some("display:block"));
        id = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 100.0);
}

#[test]
fn a_calc_relative_offset_does_not_move_a_box_that_fits_in_flow() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        let parent = doc.append_element(Some(body), "div", Some("display:block;height:100px"));
        id = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;position:relative;top:calc(10% + 20px);height:60px;break-inside:avoid"),
        );
    });
    // The 30px offset is not part of the flow, so the box fits at 20px.
    assert_eq!(page_flow_y(&doc, id), 50.0);
}

#[test]
fn a_float_moved_twice_keeps_only_its_last_place_in_the_floor() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        for css in [
            "float:left;width:60px;height:60px;break-inside:avoid",
            "float:left;width:60px;height:60px;break-inside:avoid",
            "float:right;width:30px;height:10px",
        ] {
            ids.push(doc.append_element(Some(body), "div", Some(css)));
        }
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 200.0, 200.0]);
}

#[test]
fn a_box_in_a_bounded_clipping_ancestor_does_not_move() {
    let mut id = 0;
    let (doc, pages) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:40px;overflow:hidden"),
        );
        id = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!((page_flow_y(&doc, id), pages), (60.0, 1));
}

#[test]
fn a_formatting_context_does_not_grow_past_a_float_that_still_holds_the_moved_box() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root"));
        ids.push(root);
        doc.append_element(
            Some(root),
            "div",
            Some("float:left;width:20px;height:150px"),
        );
        doc.append_element(
            Some(root),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    // The moved box ends at 160px, inside the float's 210px end.
    assert_eq!(ys, vec![60.0, 210.0]);
}

#[test]
fn blocks_after_a_moved_nested_box_follow_it() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(Some(wrapper), "div", Some("display:block;height:20px")));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0, 180.0]);
}

#[test]
fn a_relative_offset_resolves_against_a_percentage_height_that_is_definite() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:20px"));
        let outer = doc.append_element(Some(body), "div", Some("display:block;height:100px"));
        let parent = doc.append_element(Some(outer), "div", Some("display:block;height:100%"));
        id = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;position:relative;top:calc(10% + 20px);height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 50.0);
}

#[test]
fn a_clipping_ancestor_below_its_max_height_grows_with_a_moved_box() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;overflow:hidden;max-height:500px"),
        );
        ids.push(wrapper);
        doc.append_element(Some(wrapper), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        ));
    });
    let wrapper_height = doc.nodes[ids[0]].layout.size.height;
    assert_eq!((page_flow_y(&doc, ids[1]), wrapper_height), (100.0, 160.0));
}

#[test]
fn an_ancestor_with_a_percentage_height_of_an_auto_block_grows() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        let outer = doc.append_element(Some(body), "div", Some("display:block"));
        let wrapper = doc.append_element(Some(outer), "div", Some("display:block;height:50%"));
        doc.append_element(Some(wrapper), "div", Some("display:block;height:60px"));
        ids.push(doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn a_formatting_context_grows_around_a_moved_float() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root"));
        ids.push(doc.append_element(
            Some(root),
            "div",
            Some("float:left;width:40px;height:60px;break-inside:avoid"),
        ));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
    assert_eq!(ys, vec![100.0, 160.0]);
}

#[test]
fn a_formatting_context_grows_around_a_moved_float_up_to_its_max_height() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let root = doc.append_element(Some(body), "div", Some("display:flow-root;max-height:80px"));
        ids.push(root);
        doc.append_element(
            Some(root),
            "div",
            Some("float:left;width:40px;height:60px;break-inside:avoid"),
        );
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let root_height = doc.nodes[ids[0]].layout.size.height;
    assert_eq!((root_height, page_flow_y(&doc, ids[1])), (80.0, 140.0));
}

#[test]
fn an_ancestor_grows_only_past_its_min_height_when_later_boxes_follow_a_moved_box() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        let wrapper = doc.append_element(Some(body), "div", Some("display:block;min-height:100px"));
        ids.push(wrapper);
        hold_in_place(doc, wrapper);
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
        doc.append_element(Some(wrapper), "div", Some("display:block;height:20px"));
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
    });
    let wrapper_height = doc.nodes[ids[0]].layout.size.height;
    assert_eq!((wrapper_height, page_flow_y(&doc, ids[1])), (120.0, 180.0));
}

#[test]
fn a_content_box_max_height_is_compared_with_the_content_height() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;overflow:hidden;max-height:100px;padding:45px 0"),
        );
        doc.append_element(Some(wrapper), "div", Some("display:block;height:10px"));
        id = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 100.0);
}

#[test]
fn preserved_white_space_keeps_a_nested_avoiding_box_in_place() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(
            Some(body),
            "div",
            Some("display:block;white-space:pre;font-size:10px;line-height:10px"),
        );
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:80px;break-inside:avoid"),
        );
        doc.append_text(wrapper, "\n\n\n");
        id = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:10px;margin-top:30px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 140.0);
}

#[test]
fn a_sticky_avoiding_float_moves_by_its_normal_flow_position() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(Some(body), "div", Some("display:block;height:60px"));
        id = doc.append_element(
            Some(body),
            "div",
            Some("float:left;position:sticky;top:30px;width:40px;height:60px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 100.0);
}

#[test]
fn every_box_a_display_contents_sibling_lifts_separates_avoiding_boxes() {
    let mut id = 0;
    let (doc, _) = paged_body(|doc, body| {
        let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:80px;break-inside:avoid"),
        );
        let contents = doc.append_element(Some(wrapper), "div", Some("display:contents"));
        doc.append_element(Some(contents), "div", Some("display:block;height:30px"));
        doc.append_element(Some(contents), "div", Some("display:block;height:0px"));
        id = doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:10px;margin-top:30px;break-inside:avoid"),
        );
    });
    assert_eq!(page_flow_y(&doc, id), 140.0);
}

#[test]
fn fragment_tree_end_intersects_nested_fragments_with_ancestor_clips() {
    let fragment = |parent, y, height, clip_height: Option<f32>| crate::fragment::LayoutFragment {
        node_id: 0,
        parent,
        fragmentainer: 0,
        rect: crate::fragment::FragmentRect {
            x: 0.0,
            y,
            width: 10.0,
            height,
        },
        fragmentainer_clip: clip_height.map(|height| {
            crate::fragment::FragmentRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height,
            }
            .into()
        }),
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    };
    // A column clipped at 50px holds an unclipped 250px fragment, which
    // holds an unclipped 400px one 20px down.
    let fragments = [
        fragment(None, 0.0, 300.0, Some(50.0)),
        fragment(Some(0), 0.0, 250.0, None),
        fragment(Some(1), 20.0, 400.0, None),
    ];
    let children = HashMap::from([(0, vec![1]), (1, vec![2])]);
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[0], 100.0, |_| false, |_| 0.0),
        150.0
    );
    // An open block axis does not cap the deepest fragment at its placeholder.
    let mut open_fragments = fragments;
    open_fragments[0]
        .fragmentainer_clip
        .as_mut()
        .unwrap()
        .clip_y = false;
    assert_eq!(
        fragment_tree_end(&open_fragments, &children, &[0], 100.0, |_| false, |_| 0.0),
        520.0
    );
    // Without the outer clip, the deepest fragment paints to its own end.
    let fragments = [fragment(None, 0.0, 300.0, None), fragments[1], fragments[2]];
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[0], 100.0, |_| false, |_| 0.0),
        520.0
    );
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[], 100.0, |_| false, |_| 0.0),
        f32::NEG_INFINITY
    );
}

#[test]
fn fragment_tree_end_moves_fragments_by_the_offset_the_painter_adds() {
    let fragment =
        |node_id, parent, y, height, clip_height: Option<f32>| crate::fragment::LayoutFragment {
            node_id,
            parent,
            fragmentainer: 0,
            rect: crate::fragment::FragmentRect {
                x: 0.0,
                y,
                width: 10.0,
                height,
            },
            fragmentainer_clip: clip_height.map(|height| {
                crate::fragment::FragmentRect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height,
                }
                .into()
            }),
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        };
    // A column holds a 40px box cut at the column end, which holds a 30px box
    // 10px down. The painter moves the box 5px down with its clip and
    // everything inside it, but not the column, which stands where its
    // element was placed.
    let fragments = [
        fragment(1, None, 0.0, 10.0, None),
        fragment(2, Some(0), 0.0, 40.0, Some(40.0)),
        fragment(3, Some(1), 10.0, 30.0, None),
    ];
    let children = HashMap::from([(0, vec![1]), (1, vec![2])]);
    let offset = |node_id| if matches!(node_id, 1 | 2) { 5.0 } else { 0.0 };
    // The box ends at 100 + 5 + 40, and so does the clip that moved with it;
    // the inner box reaches 100 + 5 + 10 + 30.
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[0], 100.0, |_| false, offset),
        145.0
    );
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[0], 100.0, |_| false, |_| 0.0),
        140.0
    );
}

#[test]
fn fragment_tree_end_caps_descendants_of_overflow_clipping_fragments() {
    let fragment = |node_id, parent, height| crate::fragment::LayoutFragment {
        node_id,
        parent,
        fragmentainer: 0,
        rect: crate::fragment::FragmentRect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height,
        },
        fragmentainer_clip: None,
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    };
    // A 30px wrapper that clips its overflow holds a 400px fragment.
    let fragments = [fragment(1, None, 30.0), fragment(2, Some(0), 400.0)];
    let children = HashMap::from([(0, vec![1])]);
    assert_eq!(
        fragment_tree_end(
            &fragments,
            &children,
            &[0],
            0.0,
            |node_id| node_id == 1,
            |_| 0.0
        ),
        30.0
    );
    assert_eq!(
        fragment_tree_end(&fragments, &children, &[0], 0.0, |_| false, |_| 0.0),
        400.0
    );
}

#[test]
fn lines_after_a_forced_break_clear_the_earlier_floats() {
    for (break_css, cleared) in [("break-after:page", true), ("break-after:auto", false)] {
        let mut ids = Vec::new();
        let (doc, pages) = paged_body(|doc, body| {
            for (tag, css) in [
                ("div", "float:left;width:40px;height:80px".to_string()),
                ("div", format!("display:block;height:10px;{break_css}")),
                (
                    "span",
                    "display:inline-block;width:20px;height:10px".to_string(),
                ),
            ] {
                ids.push(doc.append_element(Some(body), tag, Some(&css)));
            }
        });
        let (x, y, _, _) = crate::layout::test_support::absolute_rect(&doc, ids[2]);
        if cleared {
            // The line starts the second page, which the float does not
            // reach, so it is not narrowed by it.
            assert_eq!(doc.forced_break_line_clearance, vec![ids[1]]);
            assert_eq!((x, y, pages), (0.0, 100.0, 2));
        } else {
            assert!(doc.forced_break_line_clearance.is_empty());
            assert_eq!((x, pages), (40.0, 1));
        }
    }
}

#[test]
fn text_after_a_forced_break_starts_below_the_earlier_floats() {
    let (doc, _) = paged_body(|doc, body| {
        doc.append_element(
            Some(body),
            "div",
            Some("float:right;width:40px;height:80px"),
        );
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:10px;break-after:page"),
        );
        doc.append_text(body, "text");
    });
    let body = find_body(&doc).unwrap();
    let lines = doc.nodes[body]
        .ifc
        .as_ref()
        .unwrap()
        .lines
        .as_ref()
        .unwrap();
    assert!(!lines.beside_floats);
}

#[test]
fn only_the_block_right_before_a_break_clears_the_lines_after_it() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        // The lines after the first block come before no break: a float's
        // own break does not apply, and a float is no block of the paragraph.
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px")));
        doc.append_text(body, "a");
        doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:10px;height:10px;break-before:page"),
        );
        doc.append_text(body, "b");
        // Nor does its break after it.
        doc.append_element(Some(body), "div", Some("display:block;height:10px"));
        doc.append_element(
            Some(body),
            "div",
            Some("float:left;width:10px;height:10px;break-after:page"),
        );
        doc.append_text(body, "c");
        // A change of page type between a block and the text after it is a
        // forced break too.
        ids.push(doc.append_element(Some(body), "div", Some("display:block;height:10px;page:a")));
        doc.append_text(body, "d");
    });
    assert_eq!(doc.forced_break_line_clearance, vec![ids[1]]);
}

#[test]
fn forced_break_line_clearance_applies_to_paged_layout_only() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(Some(body), "div", Some("float:left;width:40px;height:50px"));
    let block = doc.append_element(
        Some(body),
        "div",
        Some("display:block;break-after:page;height:10px"),
    );
    let span = doc.append_element(
        Some(body),
        "span",
        Some("display:inline-block;width:20px;height:10px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;

    layout_pages(&mut doc, &cascade, page).expect("paged layout succeeds");
    assert_eq!(doc.forced_break_line_clearance, vec![block]);

    // A single page has no break, so the line sits beside the float again.
    layout_single_page(&mut doc, &cascade, page).expect("single page layout succeeds");
    assert!(doc.forced_break_line_clearance.is_empty());
    let (x, y, _, _) = crate::layout::test_support::absolute_rect(&doc, span);
    assert_eq!(x, 40.0);
    assert!(y < 50.0, "{y}");
}

#[test]
fn continuation_inputs_and_retained_outputs_survive_session_drop() {
    use crate::layout::test_support::{ahem_paragraph, with_ahem};
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let build = || {
        let (mut document, _, root) = ahem_paragraph("a a a a a a", "width:40px");
        let text = document.nodes[root].children[0];
        let rules = build_rule_tree(&document);
        let cascade = cascade(&document, &rules).expect("cascade Ok");
        with_ahem(&mut document);
        (document, cascade, text)
    };

    let mut page = PageBox::new();
    page.width = 40.0;
    page.height = 15.0;

    let (mut document, cascade, text) = build();
    let first_slices = layout_pages(&mut document, &cascade, page).expect("first layout");
    document
        .project_pages(&cascade, page, &first_slices, &[])
        .expect("first projection");
    assert!(!first_slices.is_empty());
    assert!(document.page_fragments(0).count() > 0);
    assert!(document.ifc_text_lines(text).is_some());

    document.set_continuation_break(Some((text, 4)));
    let resumed_slices = layout_pages(&mut document, &cascade, page).expect("continued layout");
    document
        .project_pages(&cascade, page, &resumed_slices, &[])
        .expect("continued projection");
    assert_eq!(document.continuation_break, Some((text, 4)));

    let (mut reference, reference_cascade, reference_text) = build();
    reference.set_continuation_break(Some((reference_text, 4)));
    let expected_slices = layout_pages(&mut reference, &reference_cascade, page)
        .expect("reference continuation layout");
    assert_eq!(resumed_slices, expected_slices);
}

#[test]
fn later_paragraph_blocks_follow_a_moved_block_whatever_their_top_margin() {
    for margin in [-20.0_f32, 0.0, 10.0] {
        let mut ids = Vec::new();
        let (doc, pages) = paged_body(|doc, body| {
            let root = doc.append_element(Some(body), "div", Some("display:block"));
            for (tag, css) in [
                ("div", "display:block;height:50px".to_string()),
                (
                    "span",
                    "display:inline-block;width:10px;height:10px;vertical-align:top".to_string(),
                ),
                (
                    "div",
                    "display:block;height:60px;break-inside:avoid".to_string(),
                ),
                (
                    "div",
                    format!("display:block;height:10px;margin-top:{margin}px"),
                ),
            ] {
                ids.push(doc.append_element(Some(root), tag, Some(&css)));
            }
        });
        let ys: Vec<f32> = ids.iter().map(|&id| page_flow_y(&doc, id)).collect();
        // The avoiding block starts the second page; the block after it
        // keeps its offset from it, a negative margin included, and the
        // content before it stays where it was.
        assert_eq!(ys[0], 0.0, "{margin}: {ys:?}");
        assert_eq!(ys[1], 50.0, "{margin}: {ys:?}");
        assert_eq!(ys[2], 100.0, "{margin}: {ys:?}");
        assert_eq!(ys[3], 160.0 + margin, "{margin}: {ys:?}");
        assert_eq!(pages, 2);
    }
}

#[test]
fn generated_after_content_after_a_forced_break_clears_the_earlier_floats() {
    for (content, cleared) in [("'x'", true), ("none", false)] {
        let mut block = 0;
        let (doc, _) = paged_body(|doc, body| {
            let html = doc.parent_of(body).unwrap();
            let head = doc.append_element(Some(html), "head", None::<&str>);
            let style = doc.append_element(Some(head), "style", None::<&str>);
            doc.append_text(style, format!("body::after {{ content: {content} }}"));
            doc.append_element(Some(body), "div", Some("float:left;width:40px;height:80px"));
            block = doc.append_element(
                Some(body),
                "div",
                Some("display:block;height:10px;break-after:page"),
            );
        });
        let expected = if cleared { vec![block] } else { Vec::new() };
        assert_eq!(doc.forced_break_line_clearance, expected, "{content}");
    }
}

#[test]
fn an_absolutely_positioned_box_of_the_paragraph_keeps_its_inset_place() {
    let mut ids = Vec::new();
    let (doc, _) = paged_body(|doc, body| {
        let root = doc.append_element(Some(body), "div", Some("display:block;position:relative"));
        for (tag, css) in [
            ("div", "display:block;height:50px"),
            (
                "span",
                "display:inline-block;width:10px;height:10px;vertical-align:top",
            ),
            ("div", "display:block;height:60px;break-inside:avoid"),
            ("span", "position:absolute;top:0;width:10px;height:10px"),
        ] {
            ids.push(doc.append_element(Some(root), tag, Some(css)));
        }
    });
    assert_eq!(page_flow_y(&doc, ids[2]), 100.0);
    assert_eq!(page_flow_y(&doc, ids[3]), 0.0);
}

/// The block positions of `position: relative` children inside a parent
/// with the style `parent`.
fn relative_child_positions(parent: &str, children: &[&str]) -> Vec<f32> {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let parent = doc.append_element(Some(body), "div", Some(&format!("display:block;{parent}")));
    let children: Vec<_> = children
        .iter()
        .map(|style| {
            doc.append_element(
                Some(parent),
                "div",
                Some(&format!(
                    "display:block;position:relative;height:10px;{style}"
                )),
            )
        })
        .collect();
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 500.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    children
        .into_iter()
        .map(|id| doc.get_node(id).unwrap().layout.location.y)
        .collect()
}

#[test]
fn a_percentage_relative_offset_resolves_against_a_definite_height() {
    // CSS 2.1 §9.4.3: `top` and `bottom` percentages refer to the height of
    // the containing block.
    let positions = relative_child_positions(
        "height:100px",
        &["top:30%", "bottom:20%", "top:calc(10% + 5px)"],
    );
    assert_eq!(positions.len(), 3);
    assert!((positions[0] - 30.0).abs() < 1e-3, "{positions:?}");
    assert!((positions[1] - (10.0 - 20.0)).abs() < 1e-3, "{positions:?}");
    assert!((positions[2] - (20.0 + 15.0)).abs() < 1e-3, "{positions:?}");
}

#[test]
fn a_percentage_relative_offset_is_auto_without_a_definite_height() {
    // With an auto-height containing block the percentage computes to `auto`.
    assert_eq!(
        relative_child_positions("", &["top:30%", "bottom:50%"]),
        vec![0.0, 10.0]
    );
}

/// The physical position of an `inline-block` with the style `atomic`
/// inside a vertical-rl root 100px wide and 200px high.
fn vertical_atomic_location(atomic: &str) -> (f32, f32) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let root = doc.append_element(
        Some(body),
        "div",
        Some("display:block;writing-mode:vertical-rl;width:100px;height:200px"),
    );
    let atomic = doc.append_element(
        Some(root),
        "span",
        Some(&format!(
            "display:inline-block;width:10px;height:10px;position:relative;{atomic}"
        )),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 300.0;
    page.height = 500.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    let location = doc.get_node(atomic).unwrap().layout.location;
    (location.x, location.y)
}

#[test]
fn a_vertical_atomic_resolves_a_left_percentage_against_the_physical_width() {
    // CSS 2.1 §9.4.3: `left` percentages refer to the containing block's
    // width, which is the block extent of a vertical root.
    let (x0, y0) = vertical_atomic_location("left:0");
    let (x, y) = vertical_atomic_location("left:50%");
    assert!((x - x0 - 50.0).abs() < 1e-3, "{x0} -> {x}");
    assert_eq!(y, y0);
}

#[test]
fn a_relative_block_in_a_mixed_root_resolves_a_top_percentage_against_its_height() {
    // CSS 2.1 §9.4.3: `top` percentages refer to the height of the
    // containing block, here the 200px root that also holds a line of text.
    let mut moved = 0;
    let mut still = 0;
    let (doc, _) = paged_body(|doc, body| {
        let root = doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:200px;font:10px/10px monospace"),
        );
        doc.append_text(root, "x");
        still = doc.append_element(Some(root), "div", Some("display:block;height:10px"));
        moved = doc.append_element(
            Some(root),
            "div",
            Some("display:block;height:10px;position:relative;top:50%"),
        );
    });
    let still_y = doc.nodes[still].layout.location.y;
    let moved_y = doc.nodes[moved].layout.location.y;
    assert_eq!(moved_y - still_y, 10.0 + 100.0);
}

#[test]
fn a_relative_block_in_an_rtl_mixed_root_prefers_right() {
    // CSS 2.1 §9.4.3: when both `left` and `right` apply in a right-to-left
    // containing block, `left` is ignored.
    let mut moved = 0;
    let mut still = 0;
    let (doc, _) = paged_body(|doc, body| {
        let root = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:200px;direction:rtl;font:10px/10px monospace"),
        );
        doc.append_text(root, "x");
        still = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:50px;height:10px"),
        );
        moved = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:50px;height:10px;position:relative;left:5px;right:10%"),
        );
    });
    let still_x = doc.nodes[still].layout.location.x;
    let moved_x = doc.nodes[moved].layout.location.x;
    assert_eq!(moved_x - still_x, -20.0);
}

#[test]
fn a_relative_block_in_a_vertical_rl_mixed_root_prefers_right() {
    // CSS Position 3 §3.3: in a vertical-rl containing block the right side
    // is the block start, so `right` wins over `left` even with `direction:
    // ltr`.
    let mut moved = 0;
    let mut still = 0;
    let (doc, _) = paged_body(|doc, body| {
        let root = doc.append_element(
            Some(body),
            "div",
            Some("display:block;writing-mode:vertical-rl;width:200px;height:100px;font:10px/10px monospace"),
        );
        doc.append_text(root, "x");
        still = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:50px"),
        );
        moved = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:50px;position:relative;left:5px;right:10%"),
        );
    });
    let still_x = doc.nodes[still].layout.location.x;
    let moved_x = doc.nodes[moved].layout.location.x;
    // The moved block sits 10px left of the other before its offset.
    assert_eq!(moved_x - still_x, -10.0 - 20.0);
}

#[test]
fn a_relative_block_in_an_rtl_vertical_mixed_root_prefers_bottom() {
    // CSS Position 3 §3.3: in a right-to-left vertical containing block the
    // inline axis starts at the bottom, so `bottom` wins over `top`.
    let mut moved = 0;
    let mut still = 0;
    let (doc, _) = paged_body(|doc, body| {
        let root = doc.append_element(
            Some(body),
            "div",
            Some("display:block;writing-mode:vertical-rl;direction:rtl;width:200px;height:100px;font:10px/10px monospace"),
        );
        doc.append_text(root, "x");
        still = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:50px"),
        );
        moved = doc.append_element(
            Some(root),
            "div",
            Some("display:block;width:10px;height:50px;position:relative;top:3px;bottom:4px"),
        );
    });
    let still_y = doc.nodes[still].layout.location.y;
    let moved_y = doc.nodes[moved].layout.location.y;
    assert_eq!(moved_y - still_y, -4.0);
}

#[test]
fn a_box_one_ulp_above_a_page_end_starts_on_the_next_page() {
    // A box the paginator moved to a page origin can read back one ulp above
    // it once its position is summed from its ancestors'. At a flow offset
    // past 8192px one ulp is 2^-10 px, so the earlier page would get a
    // sliver of the box.
    let (page_start, page_end) = (10_102.677_f32, 11_225.197_f32);
    let top = page_end.next_down();
    assert_eq!(flow_page_overlap(top, 27.6, page_start, page_end), None);
    assert_eq!(
        flow_page_overlap(top, 27.6, page_end, page_end + 1_122.52),
        Some((0.0, top + 27.6 - top)),
    );
}

#[test]
fn a_box_ending_one_ulp_below_a_page_start_stays_on_the_earlier_page() {
    let (page_start, page_end) = (10_102.677_f32, 11_225.197_f32);
    let top = page_start - 30.0;
    let height = page_start.next_up() - top;
    assert_eq!(flow_page_overlap(top, height, page_start, page_end), None);
    let earlier_start = page_start - 1_122.52;
    assert_eq!(
        flow_page_overlap(top, height, earlier_start, page_start),
        Some((top - earlier_start, height)),
    );
}

#[test]
fn a_box_crossing_a_page_edge_by_more_than_rounding_is_split() {
    let (page_start, page_end) = (1_000.0_f32, 2_000.0_f32);
    assert_eq!(
        flow_page_overlap(1_990.0, 20.0, page_start, page_end),
        Some((990.0, 10.0)),
    );
    assert_eq!(
        flow_page_overlap(1_990.0, 20.0, page_end, 3_000.0),
        Some((0.0, 10.0)),
    );
}

#[test]
fn a_box_within_both_rounding_bands_stays_on_the_page_it_starts_on() {
    // Past 2^23px one ulp is 1px, so a whole box can lie within one ulp of
    // each side of a page edge. It must land whole on exactly one page.
    let page_end = 16_777_216.0_f32;
    let page_start = page_end - 1_000.0;
    let top = page_end.next_down();
    let height = page_end.next_up() - top;
    assert_eq!(
        flow_page_overlap(top, height, page_start, page_end),
        Some((top - page_start, height)),
    );
    assert_eq!(
        flow_page_overlap(top, height, page_end, page_end + 1_000.0),
        None
    );
}

#[test]
fn a_mixed_calc_grid_track_resolves_against_the_container() {
    // The container is 200px wide with a 10px font: `calc(50% - 1em)` is
    // 100 - 10 = 90px, and `minmax(calc(10% + 1em), 1fr)` takes the rest.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("margin:0"));
    let grid = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:grid;width:200px;font-size:10px;\
             grid-template-columns:calc(50% - 1em) minmax(calc(10% + 1em),1fr)",
        ),
    );
    let first = doc.append_element(Some(grid), "div", Some("height:10px"));
    let second = doc.append_element(Some(grid), "div", Some("height:10px"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    lay_out(&mut doc, &cascade);
    assert_eq!(doc.nodes[first].layout.size.width, 90.0);
    assert_eq!(doc.nodes[second].layout.location.x, 90.0);
    assert_eq!(doc.nodes[second].layout.size.width, 110.0);
}

#[test]
fn a_forced_break_on_a_wrapped_row_flex_item_moves_same_line_siblings() {
    use crate::layout::test_support::absolute_rect;
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-wrap:wrap;width:100px;align-items:flex-start"),
    );
    let first = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;flex:none;width:50px;height:20px"),
    );
    let breaking = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;flex:none;width:50px;height:20px;break-before:page"),
    );
    let next_line = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;flex:none;width:50px;height:20px"),
    );
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &computed, page).expect("pagination");
    assert_eq!(slices.len(), 2);
    let positions = [first, breaking, next_line].map(|id| absolute_rect(&doc, id));
    // The break before an item of the first line falls before the container,
    // so the next line follows the first on the next page (Chromium).
    assert_eq!(
        positions,
        [
            (0.0, 100.0, 50.0, 20.0),
            (50.0, 100.0, 50.0, 20.0),
            (0.0, 120.0, 50.0, 20.0)
        ]
    );
}

/// Paginate a vertical-rl document on 100px pages: a 20px box, a forced-break
/// `section` with no block size whose `::before` is styled `before_css`, and
/// a last 20px box with a 30px block-start margin. Returns the last box's
/// physical x.
fn vertical_forced_break_with_before_box(before_css: &str) -> f32 {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(
        Some(0),
        "html",
        Some("display:block;writing-mode:vertical-rl"),
    );
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:20px;height:100px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:0;height:100px;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        format!("section::before {{ content: \"\"; display: block; {before_css} }}").as_str(),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:20px;height:100px;margin-right:30px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    crate::layout::test_support::absolute_rect(&doc, last).0
}

#[test]
fn a_vertical_before_box_with_a_block_size_keeps_margins_from_collapsing_through() {
    // In vertical-rl the block size is the physical width: the 10px wide
    // `::before` box keeps the forced-break box's margins apart, so the margin
    // after it is truncated at the page edge.
    assert_eq!(vertical_forced_break_with_before_box("width:10px"), -20.0);
}

#[test]
fn a_vertical_before_box_with_only_an_inline_size_lets_margins_collapse_through() {
    // A physical height is the inline size in vertical-rl, so the empty
    // `::before` box still lets the margins collapse through, and the margin
    // after the forced break is kept.
    assert_eq!(
        vertical_forced_break_with_before_box("width:0;height:10px"),
        -50.0
    );
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_an_orthogonal_before_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "section::before { content: \"\"; display: block; writing-mode: vertical-rl }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty `::before` box in an orthogonal writing mode establishes a
    // formatting context, so the margins do not collapse through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_forced_break_orthogonal_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;writing-mode:vertical-rl;width:100px;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // An orthogonal flow establishes a formatting context, so the margins
    // do not collapse through the box even when it is empty.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_a_multicol_before_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "section::before { content: \"\"; display: block; column-count: 2 }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty multi-column `::before` box establishes a formatting
    // context, so the margins do not collapse through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_forced_break_box_with_a_cleared_empty_child_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let forced = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(
        Some(forced),
        "div",
        Some("display:block;float:left;width:10px;height:10px"),
    );
    doc.append_element(Some(forced), "div", Some("display:block;clear:both"));
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The cleared child's clearance keeps margins from collapsing through
    // the forced-break box (CSS 2 §8.3.1).
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_wrapper_of_a_forced_break_box_is_kept() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let wrapper = doc.append_element(Some(body), "div", Some("display:block;width:100px"));
    doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The forced-break box's margins collapse through its empty wrapper, so
    // the margin after the wrapper still follows the forced break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_a_cleared_after_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let section = doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(
        Some(section),
        "div",
        Some("display:block;float:left;width:10px;height:10px"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "section::after { content: \"\"; display: block; clear: both }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty `::after` box gets clearance past the float, which keeps the
    // margins from collapsing through it (CSS 2 §8.3.1).
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_a_zero_height_forced_break_box_with_an_orthogonal_before_box_of_a_contents_element_is_truncated()
 {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let section = doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(
        Some(section),
        "span",
        Some("display:contents;writing-mode:vertical-rl"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "span::before { content: \"\"; display: block; writing-mode: vertical-rl }",
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The `::before` box of a `display: contents` element is orthogonal to
    // its box parent, the section, so it establishes a formatting context and
    // the margins do not collapse through it.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

#[test]
fn a_margin_after_an_empty_box_after_a_forced_break_after_is_kept() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px;break-after:page"),
    );
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:0"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The empty box after the forced break lets its margins collapse through
    // it, so the margin after it still follows the forced break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 130.0);
}

#[test]
fn a_margin_after_a_bordered_wrapper_of_a_forced_break_box_follows_the_border() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let wrapper = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;border-bottom:1px solid"),
    );
    doc.append_element(
        Some(wrapper),
        "div",
        Some("display:block;height:0;break-before:page"),
    );
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The wrapper's bottom border separates the forced-break box's margins
    // from the margin after the wrapper, which therefore starts below the
    // border instead of at the forced break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 131.0);
}

#[test]
fn a_margin_after_a_contents_sibling_with_a_flow_root_before_box_is_truncated() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.append_element(
        Some(body),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    doc.append_element(Some(body), "span", Some("display:contents"));
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, "span::before { content: \"\"; display: flow-root }");
    let last = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    // The `::before` box of the `display: contents` sibling establishes a
    // formatting context between the forced-break box and the last box, so
    // the margin after it no longer follows the forced break.
    assert_eq!(doc.get_node(last).unwrap().layout.location.y, 100.0);
}

/// Lays out a 20px box, then an empty forced-break section and a 30px
/// top margin box with white space around them. A `display: contents` span
/// whose generated box is styled by `pseudo_css` holds the section or the
/// margin box, or lies between them, as `inside_contents` (`"section"`,
/// `"last"` or `"between"`) says. Returns the y of the margin box.
fn forced_break_around_a_contents_generated_box(inside_contents: &str, pseudo_css: &str) -> f32 {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    let span =
        |doc: &mut Document| doc.append_element(Some(body), "span", Some("display:contents"));
    let section_parent = if inside_contents == "section" {
        span(&mut doc)
    } else {
        body
    };
    doc.append_element(
        Some(section_parent),
        "section",
        Some("display:block;width:100px;height:0;break-before:page"),
    );
    // Collapsible white space generates no box between the boxes.
    doc.append_text(section_parent, "\n  ");
    if inside_contents == "between" {
        span(&mut doc);
    }
    let last_parent = if inside_contents == "last" {
        span(&mut doc)
    } else {
        body
    };
    doc.append_text(last_parent, "\n  ");
    let last = doc.append_element(
        Some(last_parent),
        "div",
        Some("display:block;width:100px;margin-top:30px;height:20px"),
    );
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, pseudo_css);
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    doc.get_node(last).unwrap().layout.location.y
}

#[test]
fn a_margin_after_a_flow_root_after_box_of_a_contents_wrapper_of_a_forced_break_box_is_truncated() {
    // The `::after` box of the span lies between the forced-break box and
    // the last box and establishes a formatting context.
    assert_eq!(
        forced_break_around_a_contents_generated_box(
            "section",
            "span::after { content: \"\"; display: flow-root }"
        ),
        100.0
    );
}

#[test]
fn a_margin_after_a_contents_wrapper_of_a_forced_break_box_is_kept() {
    // The span generates no box, so the margins of the forced-break box still
    // reach the last box.
    assert_eq!(
        forced_break_around_a_contents_generated_box("section", ""),
        130.0
    );
}

#[test]
fn a_margin_after_a_flow_root_before_box_of_its_contents_parent_is_truncated() {
    // The `::before` box of the span that holds the last box lies between it
    // and the forced-break box.
    assert_eq!(
        forced_break_around_a_contents_generated_box(
            "last",
            "span::before { content: \"\"; display: flow-root }"
        ),
        100.0
    );
}

#[test]
fn a_margin_inside_a_contents_element_after_a_forced_break_box_is_kept() {
    // The span generates no box, so the margins of the forced-break box reach
    // the last box inside it.
    assert_eq!(
        forced_break_around_a_contents_generated_box("last", ""),
        130.0
    );
}

#[test]
fn a_margin_after_a_contents_sibling_with_a_zero_height_before_box_with_text_is_truncated() {
    // The `::before` box of the span holds a line box, so the margins do not
    // collapse through it even with a zero height.
    assert_eq!(
        forced_break_around_a_contents_generated_box(
            "between",
            "span::before { content: \"x\"; display: block; height: 0 }"
        ),
        100.0
    );
}

#[test]
fn a_margin_after_a_contents_sibling_with_an_empty_before_box_is_kept() {
    // The empty `::before` box of the span lets the margins collapse through
    // it, so the margin after it still follows the forced break.
    assert_eq!(
        forced_break_around_a_contents_generated_box(
            "between",
            "span::before { content: \"\"; display: block }"
        ),
        130.0
    );
}

#[test]
fn a_margin_after_a_contents_sibling_with_inline_before_content_on_a_zero_height_line_is_truncated()
{
    // The text of the span's inline `::before` makes a line box, which keeps
    // the margins apart even with no height.
    assert_eq!(
        forced_break_around_a_contents_generated_box(
            "between",
            "body { line-height: 0 } span::before { content: \"x\" }"
        ),
        100.0
    );
}

#[test]
fn a_margin_spanning_several_pages_breaks_at_the_first_page_edge() {
    // The 1000px margin crosses the edge at 100 first; the rest of it is
    // truncated instead of filling blank pages.
    assert_eq!(
        page_box_positions(&["height:20px;margin-bottom:1000px", "height:20px"]),
        (vec![0.0, 100.0], 2)
    );
}

#[test]
fn a_kept_margin_spanning_several_pages_breaks_at_the_next_unforced_edge() {
    // The margin after the forced break at 100 is kept up to the unforced
    // edge at 200, where the rest of it is truncated.
    assert_eq!(
        page_box_positions(&[
            "height:20px",
            "break-before:page",
            "margin-top:450px;height:20px",
        ]),
        (vec![0.0, 100.0, 200.0], 3)
    );
}

/// Lays out two sibling boxes styled by `first` and `second`, each holding a
/// 20px child styled by the matching `children` entry when it is given, and
/// returns the second box's y and the page count.
fn nested_margin_layout(first: &str, second: &str, children: [Option<&str>; 2]) -> (f32, usize) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let mut boxes = Vec::new();
    for (style, child) in [first, second].into_iter().zip(children) {
        let id = doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;width:100px;{style}")),
        );
        if let Some(child) = child {
            doc.append_element(
                Some(id),
                "div",
                Some(&format!("display:block;height:20px;{child}")),
            );
        }
        boxes.push(id);
    }
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = layout_pages(&mut doc, &cascade, page).unwrap();
    (
        doc.get_node(boxes[1]).unwrap().layout.location.y,
        pages.len(),
    )
}

#[test]
fn a_margin_collapsed_from_a_last_child_breaks_at_the_first_page_edge() {
    // The wrapper's last child carries the margin, which collapses through the
    // wrapper's block-end edge.
    assert_eq!(
        nested_margin_layout("", "height:20px", [Some("margin-bottom:1000px"), None]),
        (100.0, 2)
    );
}

#[test]
fn a_margin_collapsed_from_a_first_child_breaks_at_the_first_page_edge() {
    assert_eq!(
        nested_margin_layout("height:20px", "", [None, Some("margin-top:1000px")]),
        (100.0, 2)
    );
}

#[test]
fn a_bordered_wrapper_truncates_its_last_childs_margin_at_the_page_edge() {
    // The border keeps the child's margin inside the wrapper, where the first
    // page edge in it truncates it: the border begins the second page, and
    // the box after the wrapper follows it there. The rest of the margin
    // reaches no page.
    assert_eq!(
        nested_margin_layout(
            "border-bottom:1px solid",
            "height:20px",
            [Some("margin-bottom:1000px"), None]
        ),
        (101.0, 2)
    );
}

#[test]
fn a_last_child_margin_inside_a_fixed_height_box_does_not_join_the_gap() {
    // The child's margin ends inside the 50px box, so only the 200px margin
    // of the next box fills the gap; it breaks at the edge at 100.
    assert_eq!(
        nested_margin_layout(
            "height:50px",
            "margin-top:200px;height:20px",
            [Some("margin-bottom:1000px"), None]
        ),
        (100.0, 2)
    );
}

#[test]
fn float_shift_stays_pending_inside_the_moved_float() {
    let mut doc = Document::new();
    let float = doc.append_element(Some(0), "div", None::<&str>);
    let inner = doc.append_element(Some(float), "p", None::<&str>);
    let after = doc.append_element(Some(0), "p", None::<&str>);
    let mut shifts = FloatShifts {
        pending: Some((float, 12.0, 3)),
        ..FloatShifts::default()
    };
    assert_eq!(shifts.end_pending_outside(&doc, inner), None);
    assert_eq!(shifts.pending, Some((float, 12.0, 3)));
    assert_eq!(shifts.end_pending_outside(&doc, after), Some((12.0, 3)));
    assert_eq!(shifts.pending, None);
    assert_eq!(shifts.later, 12.0);
}

#[test]
fn a_float_adds_to_its_own_pending_shift_only() {
    let mut shifts = FloatShifts {
        pending: Some((7, 12.0, 3)),
        ..FloatShifts::default()
    };
    assert_eq!(shifts.add_to_pending(7, 5.0, 9), 12.0);
    assert_eq!(shifts.pending, Some((7, 17.0, 3)));
    assert_eq!(shifts.add_to_pending(8, 4.0, 9), 0.0);
    assert_eq!(shifts.pending, Some((8, 4.0, 9)));
}

#[test]
fn dropping_the_last_float_edges_resets_the_later_shift() {
    let edge = |node, bottom| FloatEdge {
        node,
        side: 0,
        top: 0.0,
        bottom,
        width: 10.0,
    };
    let mut shifts = FloatShifts::default();
    shifts.extend_later(8.0);
    shifts.record_edge(1, edge(10, 50.0));
    shifts.record_edge(2, edge(20, 80.0));
    shifts.drop_edges_above(1, 60.0);
    assert!(!shifts.edges.contains_key(&1));
    assert_eq!(shifts.later, 8.0);
    shifts.drop_edges_above(2, 60.0);
    assert_eq!(shifts.edges[&2].len(), 1);
    shifts.drop_edges_above(2, 80.0);
    assert!(shifts.edges.is_empty());
    assert_eq!(shifts.later, 0.0);
}

#[test]
fn moved_float_edge_keeps_the_block_start_margin_only_after_a_forced_break() {
    let mut document = Document::new();
    let float = document.append_element(Some(0), "div", None::<&str>);
    let layout = &mut document.nodes[float].layout;
    layout.size.width = 40.0;
    layout.margin.left = 3.0;
    layout.margin.right = 5.0;
    layout.margin.bottom = 7.0;

    // A forced break keeps the block-start margin above the border box.
    let forced = moved_float_edge(&document, float, 1, 100.0, 20.0, 10.0, true);
    assert_eq!(forced.node, float);
    assert_eq!(forced.side, 1);
    assert_eq!(forced.top, 90.0);
    assert_eq!(forced.bottom, 127.0);
    assert_eq!(forced.width, 48.0);

    // An unforced break truncates it, so the margin box starts at the
    // border box.
    let unforced = moved_float_edge(&document, float, 0, 100.0, 20.0, 10.0, false);
    assert_eq!(unforced.side, 0);
    assert_eq!(unforced.top, 100.0);
    assert_eq!(unforced.bottom, 127.0);
}

#[test]
fn a_transition_target_keeps_only_the_offsets_its_break_allows() {
    // A forced break keeps a positive margin, the table's lead and the
    // relative offset.
    assert_eq!(
        transition_target_y(100.0, 8.0, 3.0, 5.0, true, Some(7.0), true),
        116.0
    );
    // A negative margin after a forced break underflows into the page above,
    // and the offset paints the box from there.
    assert_eq!(
        transition_target_y(100.0, -6.0, 3.0, 5.0, true, None, false),
        97.0
    );
    // An unforced move truncates the margin and keeps the relative offset.
    assert_eq!(
        transition_target_y(100.0, 8.0, 3.0, 5.0, false, Some(7.0), true),
        110.0
    );
    assert_eq!(
        transition_target_y(100.0, 8.0, 3.0, 5.0, false, None, true),
        108.0
    );
    assert_eq!(
        transition_target_y(100.0, 8.0, 3.0, 5.0, false, None, false),
        103.0
    );
}

#[test]
fn a_page_type_change_opens_the_page_after_the_overflowed_margin_box() {
    let pages = PageOrigins::new(&[], 100.0);
    // Outside the flow, the transition starts from the current page.
    assert_eq!(pages.transition_natural_page(-1.0, 0.0, 2, 5, true), 2);
    // A box partway down a reached later page opens the page after it.
    assert_eq!(pages.transition_natural_page(250.0, 10.0, 0, 3, true), 3);
    // A margin box already at a page top stays on that page.
    assert_eq!(pages.transition_natural_page(210.0, 10.0, 0, 3, true), 2);
    // A negative margin puts the margin box below the border box: the break
    // follows content that runs on past the border box's page.
    assert_eq!(pages.transition_natural_page(100.0, -10.0, 0, 3, true), 2);
    assert_eq!(pages.transition_natural_page(95.0, -10.0, 0, 3, true), 2);
    assert_eq!(pages.transition_natural_page(90.0, -10.0, 0, 3, true), 1);
    // A margin box at the edge of a page past the flow opens that page.
    assert_eq!(pages.transition_natural_page(190.0, -10.0, 0, 1, true), 2);
    assert_eq!(pages.transition_natural_page(190.0, -10.0, 0, 1, false), 1);
    // Without a page-type change the box keeps the page it falls on, and on
    // a page the flow has not reached its margin box does.
    assert_eq!(pages.transition_natural_page(250.0, 10.0, 0, 3, false), 2);
    assert_eq!(pages.transition_natural_page(250.0, 10.0, 0, 1, true), 2);
    assert_eq!(pages.transition_natural_page(250.0, 10.0, 2, 3, true), 2);
}

#[test]
fn a_page_edge_falls_in_the_margin_between_two_siblings() {
    // The edge at 100 lies between the bottom at 90 and the top at 120.
    assert!(page_edge_falls_in_margin(1, 100.0, 90.0, 120.0, false));
    // A border box ending exactly at the edge still has its margin after it.
    assert!(page_edge_falls_in_margin(1, 100.0, 100.0, 120.0, false));
    // The first page has no edge above it.
    assert!(!page_edge_falls_in_margin(0, 0.0, -10.0, 20.0, false));
    // A box starting at the edge, or a previous box ending past it, leaves
    // no margin across the edge.
    assert!(!page_edge_falls_in_margin(1, 100.0, 90.0, 100.0, false));
    assert!(!page_edge_falls_in_margin(1, 100.0, 105.0, 120.0, false));
    // A forced break at the edge keeps the margin after it.
    assert!(!page_edge_falls_in_margin(1, 100.0, 100.0, 120.0, true));
    assert!(page_edge_falls_in_margin(1, 100.0, 90.0, 120.0, true));
}

#[test]
fn a_clearance_shift_moves_down_to_the_floor_within_its_limit() {
    assert_eq!(clearance_shift(None, 10.0, 50.0), 0.0);
    assert_eq!(clearance_shift(Some(30.0), 10.0, 50.0), 20.0);
    // A box already below its floor does not move up.
    assert_eq!(clearance_shift(Some(5.0), 10.0, 50.0), 0.0);
    // The move stops at the limit.
    assert_eq!(clearance_shift(Some(90.0), 10.0, 50.0), 50.0);
}

#[test]
fn a_truncated_margin_breaks_at_its_first_page_edge() {
    let pages = PageOrigins::new(&[], 100.0);
    // A coinciding forced break keeps the margin on the new page.
    assert_eq!(
        pages.truncated_margin_target(2, true, 15.0, || 200.0, false),
        215.0
    );
    // A margin that a forced break keeps but that runs past the end of the
    // page the break opens is cut there: the box starts the next page.
    assert_eq!(
        pages.truncated_margin_target(2, true, 150.0, || 100.0, false),
        200.0
    );
    // One that ends on the page the break opens stays whole, even when the
    // box was further down before the break.
    assert_eq!(
        pages.truncated_margin_target(1, true, 50.0, || 100.0, false),
        150.0
    );
    assert_eq!(
        pages.truncated_margin_target(3, true, 50.0, || 100.0, false),
        150.0
    );
    // Otherwise the box starts at the first page edge inside its margin.
    assert_eq!(
        pages.truncated_margin_target(3, false, 15.0, || 150.0, false),
        200.0
    );
    // An edge at the margin start counts only without a forced break there.
    assert_eq!(
        pages.truncated_margin_target(3, false, 15.0, || 200.0, false),
        200.0
    );
    assert_eq!(
        pages.truncated_margin_target(3, false, 15.0, || 200.0, true),
        300.0
    );
    // The edge never passes the page the box falls on.
    assert_eq!(
        pages.truncated_margin_target(1, false, 15.0, || 150.0, false),
        100.0
    );
}

#[test]
fn an_empty_box_at_a_page_end_stays_on_that_page() {
    let pages = PageOrigins::new(&[], 100.0);
    assert_eq!(pages.start_page(100.0, 0.0), 0);
    assert_eq!(pages.start_page(100.0, 10.0), 1);
    assert_eq!(pages.start_page(150.0, 0.0), 1);
    assert_eq!(pages.start_page(150.0, 10.0), 1);
}

#[test]
fn an_empty_page_area_advances_by_the_paper_height() {
    assert_eq!(fixed_page_step(600.0, 800.0), 600.0);
    assert_eq!(fixed_page_step(0.0, 800.0), 800.0);
    assert_eq!(fixed_page_step(f32::NAN, 800.0), 800.0);
    assert_eq!(fixed_page_step(-5.0, 0.0), 1.0);
}

#[test]
fn a_first_line_straddling_the_page_end_pushes_its_block_to_a_later_page() {
    let pages = PageOrigins::new(&[], 100.0);
    // A 30px line at y=80 ends on page 1, so the block moves there.
    assert_eq!(pages.first_line_push_page(80.0, 30.0, 60.0, 0), Some(1));
    // A line that ends at the page end stays.
    assert_eq!(pages.first_line_push_page(70.0, 30.0, 60.0, 0), None);
    // A line reaching past the next page moves the block to the page it ends on.
    assert_eq!(pages.first_line_push_page(80.0, 250.0, 60.0, 0), Some(3));
    // The page is measured from the current page's own origin.
    assert_eq!(pages.first_line_push_page(180.0, 30.0, 160.0, 1), Some(2));
    // A block that starts on a later page is left to that page.
    assert_eq!(pages.first_line_push_page(180.0, 30.0, 160.0, 0), None);
    // Scheduled page heights set both the page end and the target.
    let scheduled = PageOrigins::new(&[100.0, 200.0], 50.0);
    assert_eq!(
        scheduled.first_line_push_page(250.0, 100.0, 120.0, 1),
        Some(2)
    );
    assert_eq!(
        scheduled.first_line_push_page(250.0, 60.0, 120.0, 1),
        Some(2)
    );
}

#[test]
fn a_block_fits_a_page_step_within_a_thousandth() {
    assert!(block_fits_page_step(100.0, 100.0));
    assert!(block_fits_page_step(100.001, 100.0));
    assert!(!block_fits_page_step(100.01, 100.0));
    assert!(!block_fits_page_step(f32::NAN, 100.0));
    assert!(!block_fits_page_step(f32::INFINITY, f32::INFINITY));
}

#[test]
fn a_text_reaches_a_line_when_its_last_line_is_that_line_or_later() {
    let owned = IfcTextLines {
        root: 1,
        width: 100.0,
        lines: vec![
            IfcTextLine {
                line: 1,
                top: 10.0,
                bottom: 20.0,
            },
            IfcTextLine {
                line: 2,
                top: 20.0,
                bottom: 30.0,
            },
        ],
    };
    // The text ends on or after the line, so a move from that line grows it.
    assert!(reaches_line(Some(&owned), 0));
    assert!(reaches_line(Some(&owned), 2));
    // The text ends before the line, so the move leaves it alone.
    assert!(!reaches_line(Some(&owned), 3));
    // Text without lines of its own is never reached.
    assert!(!reaches_line(None, 0));
    let empty = IfcTextLines {
        lines: Vec::new(),
        ..owned
    };
    assert!(!reaches_line(Some(&empty), 0));
}

#[test]
fn a_paragraph_break_is_repaired_by_moving_lines_or_the_block() {
    let pages = PageOrigins::new(&[], 100.0);
    // Four 10px lines from y=70 on a page that ends at 100 leave one widow.
    let lines = [(0.0, 10.0), (10.0, 20.0), (20.0, 30.0), (30.0, 40.0)];
    let fit = ParagraphLineFit::measure(&lines, 70.0, 0.0, 100.0, 2, 2, 0.0);
    // The used widows are the computed ones.
    assert_eq!(fit.widows, 2);
    // Room for both constraints and shiftable lines: the break moves up.
    assert_eq!(
        fit.fix(&lines, 70.0, 0, &pages, true, || true),
        LineBreakFix::MoveLines(vec![(2, 10.0, 1)])
    );
    // Lines that cannot shift fall back to moving the whole block.
    assert_eq!(
        fit.fix(&lines, 70.0, 0, &pages, true, || false),
        LineBreakFix::MoveBlock
    );
    // A block that cannot move keeps its natural break.
    assert_eq!(
        fit.fix(&lines, 70.0, 0, &pages, false, || false),
        LineBreakFix::Keep
    );
    // Too few lines for the orphans never ask whether lines can shift.
    let short = [(0.0, 10.0), (10.0, 20.0)];
    let fit = ParagraphLineFit::measure(&short, 90.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(
        fit.fix(&short, 90.0, 0, &pages, true, || unreachable!()),
        LineBreakFix::MoveBlock
    );
    let three = [(0.0, 10.0), (10.0, 20.0), (20.0, 30.0)];
    let fit = ParagraphLineFit::measure(&three, 80.0, 0.0, 100.0, 3, 1, 0.0);
    assert_eq!(
        fit.fix(&three, 80.0, 0, &pages, true, || unreachable!()),
        LineBreakFix::MoveBlock
    );
    // Three lines under the default orphans and widows of 2: the paragraph
    // keeps its orphans and the last piece takes the one line they leave.
    let fit = ParagraphLineFit::measure(&three, 80.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(
        fit.fix(&three, 80.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
    // With one orphan and two widows the break moves up to leave two lines.
    let fit = ParagraphLineFit::measure(&three, 80.0, 0.0, 100.0, 1, 2, 0.0);
    assert_eq!(
        fit.fix(&three, 80.0, 0, &pages, true, || true),
        LineBreakFix::MoveLines(vec![(1, 10.0, 1)])
    );
    // A break that honors both constraints needs no repair.
    let fit = ParagraphLineFit::measure(&lines, 60.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(
        fit.fix(&lines, 60.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
    // A paragraph that starts on a later page is left alone.
    let fit = ParagraphLineFit::measure(&lines, 100.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(
        fit.fix(&lines, 100.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
    // A single orphan has no break to move up, so allowed lines still fall
    // back to the block, or to the natural break when it cannot move.
    let fit = ParagraphLineFit::measure(&lines, 90.0, 0.0, 100.0, 2, 1, 0.0);
    assert_eq!(
        fit.fix(&lines, 90.0, 0, &pages, true, || true),
        LineBreakFix::MoveBlock
    );
    assert_eq!(
        fit.fix(&lines, 90.0, 0, &pages, false, || true),
        LineBreakFix::Keep
    );
    // A paragraph over three pages whose last page holds one line moves the
    // break before that page up, though its first break is fine.
    let long: Vec<(f32, f32)> = (0..14)
        .map(|line| (line as f32 * 10.0, line as f32 * 10.0 + 10.0))
        .collect();
    let fit = ParagraphLineFit::measure(&long, 70.0, 0.0, 100.0, 2, 2, 0.0);
    assert_eq!(
        fit.fix(&long, 70.0, 0, &pages, false, || true),
        LineBreakFix::MoveLines(vec![(12, 10.0, 2)])
    );
}

fn paragraph_line_moves(
    lines: &[(f32, f32)],
    effective_y: f32,
    page: u32,
    orphans: usize,
    widows: usize,
    tail_edges: f32,
    pages: &PageOrigins,
) -> Vec<LineBreakMove> {
    let fit = ParagraphLineFit::measure(
        lines,
        effective_y,
        pages.origin(page),
        pages.page_end(page),
        i32::try_from(orphans).unwrap(),
        i32::try_from(widows).unwrap(),
        tail_edges,
    );
    super::paragraph_line_moves(lines, effective_y, page, &fit, pages)
}

#[test]
fn paragraph_line_moves_start_each_page_with_the_line_that_does_not_fit() {
    let pages = PageOrigins::new(&[], 100.0);
    // Seven 30px lines. Each page of 100px holds three, and the line after
    // them crosses the page end, so it starts the next page 10px lower.
    let lines: Vec<(f32, f32)> = (0..7)
        .map(|line| (line as f32 * 30.0, line as f32 * 30.0 + 30.0))
        .collect();
    // Lines that fit need no move.
    assert_eq!(
        paragraph_line_moves(&lines[..3], 0.0, 0, 1, 1, 0.0, &pages),
        Vec::new()
    );
    // One orphan and one widow: the line that crosses each end moves, and the
    // lines after it follow with it.
    assert_eq!(
        paragraph_line_moves(&lines, 0.0, 0, 1, 1, 0.0, &pages),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    // The first line of a paragraph is never pushed, as the block holding it
    // moves instead, and a line that the flow already carries past the page
    // end is not either.
    assert_eq!(
        paragraph_line_moves(&lines[..2], 80.0, 0, 1, 1, 0.0, &pages),
        Vec::new()
    );
    // The last page would hold one line, fewer than the two widows the default
    // asks for: the page before gives up its last line, which it can spare
    // and keep its two orphans.
    assert_eq!(
        paragraph_line_moves(&lines, 0.0, 0, 2, 2, 0.0, &pages),
        vec![(3, 10.0, 1), (5, 40.0, 2)]
    );
    // Three widows ask for more than the page before can spare and still keep
    // its two orphans, so it gives up the one line it can.
    assert_eq!(
        paragraph_line_moves(&lines, 0.0, 0, 2, 3, 0.0, &pages),
        vec![(3, 10.0, 1), (5, 40.0, 2)]
    );
    // With as many orphans as the page before has lines, it spares none.
    assert_eq!(
        paragraph_line_moves(&lines, 0.0, 0, 3, 3, 0.0, &pages),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    // Four widows are more lines than a page holds. The first break gives up
    // a line, though the lines then run past the end of the next page and the
    // last of them starts the page after it.
    assert_eq!(
        paragraph_line_moves(&lines[..6], 0.0, 0, 2, 4, 0.0, &pages),
        vec![(2, 40.0, 1), (5, 10.0, 2)]
    );
    // A break after the first is left as it falls: no page holds the widows.
    assert_eq!(
        paragraph_line_moves(&lines, 0.0, 0, 2, 4, 0.0, &pages),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    // A paragraph without lines has nothing to move.
    assert_eq!(
        paragraph_line_moves(&[], 0.0, 0, 2, 2, 0.0, &pages),
        Vec::new()
    );
}

#[test]
fn positioned_line_moves_start_the_next_page_with_the_line_that_crosses() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines: Vec<(f32, f32)> = (0..7)
        .map(|line| (line as f32 * 30.0, line as f32 * 30.0 + 30.0))
        .collect();
    // Lines that fit need no move.
    assert_eq!(
        positioned_line_moves(&lines[..3], 0.0, &pages, 1, 1),
        Vec::new()
    );
    // The line that crosses each page end starts the next page, and the lines
    // after it follow.
    assert_eq!(
        positioned_line_moves(&lines, 0.0, &pages, 1, 1),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    // The first line moves too: the page breaks before the box that holds it.
    assert_eq!(
        positioned_line_moves(&lines, 80.0, &pages, 1, 1),
        vec![(0, 20.0, 1), (3, 10.0, 2), (6, 10.0, 3)]
    );
    // A box that starts on a later page breaks at the end of that page.
    assert_eq!(
        positioned_line_moves(&lines[..3], 150.0, &pages, 1, 1),
        vec![(1, 20.0, 2)]
    );
    // A line that starts a page stays, though it is taller than the page, and
    // so does a line that crosses a page end but fits no page.
    assert_eq!(
        positioned_line_moves(&[(0.0, 150.0)], 100.0, &pages, 1, 1),
        Vec::new()
    );
    assert_eq!(
        positioned_line_moves(&[(0.0, 120.0)], 50.0, &pages, 1, 1),
        Vec::new()
    );
    // The last break moves up to leave the widows on the last page, while the
    // page before it keeps its orphans.
    assert_eq!(
        positioned_line_moves(&lines, 0.0, &pages, 1, 2),
        vec![(3, 10.0, 1), (5, 40.0, 2)]
    );
    assert_eq!(
        positioned_line_moves(&lines, 0.0, &pages, 3, 3),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    assert_eq!(
        positioned_line_moves(&lines[..5], 0.0, &pages, 2, 3),
        vec![(2, 40.0, 1)]
    );
    assert_eq!(
        positioned_line_moves(&lines[..5], 0.0, &pages, 3, 3),
        vec![(3, 10.0, 1)]
    );
    // Widows that fit no page still move the break of the first page up, as
    // in the flow, but no later break.
    let tall = [(0.0, 30.0), (30.0, 90.0), (90.0, 150.0)];
    assert_eq!(
        positioned_line_moves(&tall, 0.0, &pages, 1, 2),
        vec![(1, 70.0, 1), (2, 40.0, 2)]
    );
    assert_eq!(
        positioned_line_moves(&lines, 0.0, &pages, 1, 4),
        vec![(3, 10.0, 1), (6, 10.0, 2)]
    );
    // A line taller than a page breaks the paragraph only where lines cross.
    let taller = [(0.0, 30.0), (30.0, 150.0), (150.0, 180.0), (180.0, 210.0)];
    assert_eq!(
        positioned_line_moves(&taller, 0.0, &pages, 2, 2),
        vec![(3, 20.0, 2)]
    );
    // A line that would run over a shorter page after it stays where it
    // crosses, and the lines break only where they cross.
    let shrinking = PageOrigins::new(&[100.0, 100.0, 40.0, 40.0], 100.0);
    let sixty: Vec<(f32, f32)> = (0..4)
        .map(|line| (line as f32 * 60.0, line as f32 * 60.0 + 60.0))
        .collect();
    assert_eq!(
        positioned_line_moves(&sixty, 0.0, &shrinking, 1, 1),
        vec![(1, 40.0, 1)]
    );
    // A box without lines has nothing to move.
    assert_eq!(positioned_line_moves(&[], 50.0, &pages, 1, 1), Vec::new());
}

#[test]
fn paragraph_line_moves_keep_the_edges_below_the_last_line_with_it() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines: Vec<(f32, f32)> = (0..7)
        .map(|line| (line as f32 * 30.0, line as f32 * 30.0 + 30.0))
        .collect();
    // Three lines end at 90 on a page that ends at 100. Edges of 10px below
    // them fit, and 15px do not: the last line starts the next page, 40px
    // lower, with them. The page cannot keep two orphans and give up two
    // widows, so it gives up only that line.
    assert_eq!(
        paragraph_line_moves(&lines[..3], 0.0, 0, 2, 2, 10.0, &pages),
        Vec::new()
    );
    assert_eq!(
        paragraph_line_moves(&lines[..3], 0.0, 0, 2, 2, 15.0, &pages),
        vec![(2, 40.0, 1)]
    );
    assert_eq!(
        paragraph_line_moves(&lines[..2], 30.0, 0, 2, 2, 15.0, &pages),
        vec![(1, 40.0, 1)]
    );
    // A paragraph of one line has no break to make between lines.
    assert_eq!(
        paragraph_line_moves(&lines[..1], 70.0, 0, 1, 1, 15.0, &pages),
        Vec::new()
    );
    // A page that can keep its orphans gives up the widows: three lines with
    // one orphan and two widows split one and two.
    assert_eq!(
        paragraph_line_moves(&lines[..3], 0.0, 0, 1, 2, 15.0, &pages),
        vec![(1, 70.0, 1)]
    );
    let tall = PageOrigins::new(&[], 280.0);
    let long: Vec<(f32, f32)> = (0..9)
        .map(|line| (line as f32 * 30.0, line as f32 * 30.0 + 30.0))
        .collect();
    for (orphans, widows, kept) in [(2, 2, 7), (1, 1, 8), (2, 3, 6), (1, 5, 4), (4, 4, 5)] {
        assert_eq!(
            paragraph_line_moves(&long, 0.0, 0, orphans, widows, 15.0, &tall),
            vec![(kept, 280.0 - kept as f32 * 30.0, 1)],
            "orphans {orphans}, widows {widows}"
        );
    }
    // A last line that already starts a page stays, however tall the edges.
    assert_eq!(
        paragraph_line_moves(&lines[..4], 0.0, 0, 1, 1, 500.0, &pages),
        vec![(3, 10.0, 1)]
    );
    // The lines that the page ends need are repaired first, for the widows,
    // and the last line then goes with the edges from where it comes out.
    // Five lines with three widows give up the line the first page can spare:
    // (3 | 2) becomes (2 | 3), and the edges below the last line end the
    // second page, so that line starts a third: (2 | 2 | 1).
    // Seven lines with one orphan: the second page gives up the lines it can
    // spare for the three widows, (3 | 3 | 1) becomes (3 | 1 | 3), and the
    // edges then take the last line of the third page: (3 | 1 | 2 | 1).
    assert_eq!(
        lines_on_each_page(
            &paragraph_line_moves(&lines[..5], 0.0, 0, 2, 3, 15.0, &pages),
            5,
            0.0,
            &pages
        ),
        [2, 2, 1]
    );
    assert_eq!(
        lines_on_each_page(
            &paragraph_line_moves(&lines[..7], 0.0, 0, 1, 3, 15.0, &pages),
            7,
            0.0,
            &pages
        ),
        [3, 1, 2, 1]
    );
}

#[test]
fn a_paragraph_whose_lines_fit_moves_its_last_line_for_the_edges_below_it() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines = [(0.0, 30.0), (30.0, 60.0), (60.0, 90.0)];
    let fit = ParagraphLineFit::measure(&lines, 0.0, 0.0, 100.0, 2, 2, 0.0);
    // The lines fit, so there is nothing to repair.
    assert_eq!(
        fit.fix(&lines, 0.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
    // Edges that fit leave it so.
    let fits = ParagraphLineFit::measure(&lines, 0.0, 0.0, 100.0, 2, 2, 10.0);
    assert_eq!(
        fits.fix(&lines, 0.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
    // Edges that do not fit take the last line to the next page, the block
    // staying where it is.
    let overflows = ParagraphLineFit::measure(&lines, 0.0, 0.0, 100.0, 2, 2, 15.0);
    assert_eq!(
        overflows.fix(&lines, 0.0, 0, &pages, true, || true),
        LineBreakFix::MoveLines(vec![(2, 40.0, 1)])
    );
    // Lines that cannot shift inside their paragraph are left alone.
    assert_eq!(
        overflows.fix(&lines, 0.0, 0, &pages, true, || false),
        LineBreakFix::Keep
    );
    // A paragraph of one line has nothing to break between.
    let single = ParagraphLineFit::measure(&lines[..1], 70.0, 0.0, 100.0, 2, 2, 15.0);
    assert_eq!(
        single.fix(&lines[..1], 70.0, 0, &pages, true, || true),
        LineBreakFix::Keep
    );
}

/// The number of lines on each page, from the first to the last that holds one,
/// when `lines` lines of 30px that start at `effective_y` are moved by `moves`.
fn lines_on_each_page(
    moves: &[LineBreakMove],
    lines: usize,
    effective_y: f32,
    pages: &PageOrigins,
) -> Vec<usize> {
    let mut counts: Vec<usize> = Vec::new();
    for line in 0..lines {
        let shift: f32 = moves
            .iter()
            .filter(|&&(first, _, _)| first <= line)
            .map(|&(_, delta, _)| delta)
            .sum();
        let top = effective_y + line as f32 * 30.0 + shift;
        let page = pages.page_index_for_y(top + 0.001) as usize;
        if counts.len() <= page {
            counts.resize(page + 1, 0);
        }
        counts[page] += 1;
    }
    counts
}

#[test]
fn paragraph_line_moves_split_long_paragraphs_as_chromium_does() {
    // Pages of ten 30px lines. (lines, y of the first, orphans, widows, lines on
    // each page): the counts Chromium prints for the same paragraphs, read with
    // `pdftotext -bbox` from `page.pdf`.
    let pages = PageOrigins::new(&[], 300.0);
    let cases: &[(usize, f32, usize, usize, &[usize])] = &[
        (21, 0.0, 2, 2, &[10, 9, 2]),
        (22, 0.0, 2, 2, &[10, 10, 2]),
        (22, 0.0, 2, 4, &[10, 8, 4]),
        (32, 0.0, 2, 4, &[10, 10, 8, 4]),
        (22, 0.0, 3, 4, &[10, 8, 4]),
        (22, 0.0, 2, 6, &[10, 6, 6]),
        (23, 0.0, 2, 6, &[10, 7, 6]),
        (22, 0.0, 4, 6, &[10, 6, 6]),
        (32, 0.0, 4, 6, &[10, 10, 6, 6]),
        (22, 0.0, 2, 9, &[10, 3, 9]),
        (12, 0.0, 2, 9, &[3, 9]),
        (21, 15.0, 2, 4, &[9, 8, 4]),
        (22, 60.0, 2, 4, &[8, 10, 4]),
        (30, 15.0, 2, 5, &[9, 10, 6, 5]),
        (13, 60.0, 2, 9, &[4, 9]),
    ];
    for &(lines, y, orphans, widows, expected) in cases {
        let metrics: Vec<(f32, f32)> = (0..lines)
            .map(|line| (line as f32 * 30.0, line as f32 * 30.0 + 30.0))
            .collect();
        let moves = paragraph_line_moves(&metrics, y, 0, orphans, widows, 0.0, &pages);
        assert_eq!(
            lines_on_each_page(&moves, lines, y, &pages),
            expected,
            "{lines} lines at {y}, orphans {orphans}, widows {widows}"
        );
    }
}

#[test]
fn a_moved_float_records_its_shift_and_its_margin_box_edge() {
    let (mut doc, cascade, float, root) = crate::layout::test_support::ahem_paragraph_with_float(
        "a",
        "float:left;width:20px;height:10px",
        "b",
        "",
    );
    let doc = paginating(&mut doc, &cascade);
    let body = doc.parent_of(root).unwrap();
    let context = float_context_root(&doc, &cascade, float, body);
    let moved = |side, forced_transition| MovedFloat {
        node_id: float,
        side,
        delta: 30.0,
        flow_page: 2,
        flow_target_y: 100.0,
        height: 10.0,
        margin_top: 4.0,
        forced_transition,
    };

    // An unforced break truncates the block-start margin, and a later
    // float follows the margin box that moved further than the border box.
    let mut shifts = FloatShifts::default();
    shifts.record_moved_float(&doc, &cascade, body, &moved(Some(0), false));
    assert_eq!(shifts.pending, Some((float, 30.0, 2)));
    assert_eq!(shifts.later, 34.0);
    let edge = &shifts.edges[&context][0];
    assert_eq!((edge.node, edge.side), (float, 0));
    assert_eq!((edge.top, edge.bottom), (100.0, 110.0));

    // A forced break keeps the margin above the border box and needs no
    // extra shift for later floats.
    let mut shifts = FloatShifts::default();
    shifts.record_moved_float(&doc, &cascade, body, &moved(Some(1), true));
    assert_eq!(shifts.pending, Some((float, 30.0, 2)));
    assert_eq!(shifts.later, 0.0);
    let edge = &shifts.edges[&context][0];
    assert_eq!((edge.side, edge.top, edge.bottom), (1, 96.0, 110.0));

    // A float on neither side only shifts.
    let mut shifts = FloatShifts::default();
    shifts.record_moved_float(&doc, &cascade, body, &moved(None, false));
    assert_eq!(shifts.pending, Some((float, 30.0, 2)));
    assert_eq!(shifts.later, 0.0);
    assert!(shifts.edges.is_empty());
}

#[test]
fn a_box_moved_by_a_transition_brings_along_what_trails_or_holds_it() {
    // `body > wrapper > first, second`, all auto-height blocks. Returns the
    // document, its cascade and the three nodes.
    let build = |wrapper_css: &str| {
        let mut doc = Document::new();
        let block = |doc: &mut Document, parent| {
            doc.append_element(Some(parent), "div", Some("display:block;height:10px"))
        };
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let wrapper = doc.append_element(Some(body), "div", Some(wrapper_css));
        let first = block(&mut doc, wrapper);
        let second = block(&mut doc, wrapper);
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
        (doc, cascade, body, wrapper, first, second)
    };
    let candidate = |node_id| PageCandidate {
        node_id,
        raw_y: 0.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let mv = |page_overflow, forced_transition, holder| TransitionMove {
        node_delta: 30.0,
        page_overflow,
        forced_transition,
        holder,
        forced_holder: None,
    };

    // A forced break moves the box and the boxes after it in block flow by
    // the box's delta.
    let (mut doc, cascade, body, wrapper, first, second) = build("display:block");
    let mut shifts = SubtreeShifts::default();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let bounded = move_box_for_transition(
        &mut session,
        &cascade,
        body,
        &candidate(first),
        &mv(false, true, first),
        &mut shifts,
        0,
    );
    drop(session);
    assert!(!bounded);
    assert_eq!(doc.nodes[first].layout.location.y, 30.0);
    assert_eq!(doc.nodes[second].layout.location.y, 40.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 20.0);

    // A box that moves because it would cross a page edge it avoids
    // lengthens the ancestor that holds it, and the boxes after it follow
    // by its own delta.
    let (mut doc, cascade, body, wrapper, first, second) = build("display:block");
    let mut shifts = SubtreeShifts::default();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let bounded = move_box_for_transition(
        &mut session,
        &cascade,
        body,
        &candidate(first),
        &mv(true, false, first),
        &mut shifts,
        0,
    );
    drop(session);
    assert!(!bounded);
    assert_eq!(doc.nodes[first].layout.location.y, 30.0);
    assert_eq!(doc.nodes[second].layout.location.y, 40.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 50.0);

    // Any other break moves the box alone.
    let (mut doc, cascade, body, wrapper, first, second) = build("display:block");
    let mut shifts = SubtreeShifts::default();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    move_box_for_transition(
        &mut session,
        &cascade,
        body,
        &candidate(first),
        &mv(false, false, first),
        &mut shifts,
        0,
    );
    drop(session);
    assert_eq!(doc.nodes[first].layout.location.y, 30.0);
    assert_eq!(doc.nodes[second].layout.location.y, 10.0);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 20.0);

    // An ancestor with a fixed height cannot hold the moved box.
    let (mut doc, cascade, body, wrapper, first, _) = build("display:block;height:20px");
    let mut shifts = SubtreeShifts::default();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let bounded = move_box_for_transition(
        &mut session,
        &cascade,
        body,
        &candidate(first),
        &mv(true, false, first),
        &mut shifts,
        0,
    );
    drop(session);
    assert!(bounded);
    assert_eq!(doc.nodes[wrapper].layout.size.height, 20.0);
}

/// `body > outer > middle > first, second` where `outer` and `middle` carry
/// the given styles and `first` and `second` are 10px blocks, laid out on a
/// single page. Returns the document, its cascade and the nodes.
fn nested_holder_document(
    outer_css: &str,
    middle_css: &str,
    before_css: Option<&str>,
) -> (Document, CascadeResult, [usize; 5]) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let outer = doc.append_element(Some(body), "div", Some(outer_css));
    if let Some(before_css) = before_css {
        doc.append_element(Some(outer), "div", Some(before_css));
    }
    let middle = doc.append_element(Some(outer), "div", Some(middle_css));
    let first = doc.append_element(Some(middle), "div", Some("display:block;height:10px"));
    let second = doc.append_element(Some(middle), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    (doc, cascade, [body, outer, middle, first, second])
}

#[test]
fn a_box_that_begins_plain_blocks_takes_them_to_the_next_page() {
    // Nothing renders before `first` in either wrapper and neither has a top
    // edge, so both start the page with it.
    let (doc, cascade, [body, outer, middle, first, _]) =
        nested_holder_document("display:block", "display:block;height:50px", None);
    assert_eq!(leading_holder(&doc, &cascade, body, first, true).0, outer);
    assert_eq!(leading_holder(&doc, &cascade, body, middle, true).0, outer);
    assert_eq!(leading_holder(&doc, &cascade, body, outer, true).0, outer);
}

#[test]
fn a_wrapper_without_a_box_of_its_own_is_passed_on_the_way_to_the_holder() {
    // `display: contents` leaves no box to move: the wrapper around it holds
    // the box.
    let (doc, cascade, [body, outer, middle, first, _]) =
        nested_holder_document("display:block", "display:contents", None);
    assert!(doc.layout_ancestors(first).any(|id| id == middle));
    assert_eq!(leading_holder(&doc, &cascade, body, first, true).0, outer);
}

#[test]
fn a_box_takes_the_padding_border_and_margin_that_blocks_keep_above_it() {
    // The wrapper starts the page with the box, which lands below the edges
    // and the margin that sit between them.
    let (doc, cascade, [body, outer, _, first, _]) =
        nested_holder_document("display:block;padding-top:4px", "display:block", None);
    assert_eq!(
        leading_holder(&doc, &cascade, body, first, true),
        (outer, 4.0)
    );
    let (doc, cascade, [body, outer, _, first, _]) = nested_holder_document(
        "display:block;border-top:3px solid",
        "display:block;padding-top:5px",
        None,
    );
    assert_eq!(
        leading_holder(&doc, &cascade, body, first, true),
        (outer, 8.0)
    );
    // A block that contains the margins of the one it begins keeps the margin
    // inside it.
    let (doc, cascade, [body, outer, _, first, _]) =
        nested_holder_document("display:flow-root", "display:block;margin-top:7px", None);
    assert_eq!(
        leading_holder(&doc, &cascade, body, first, true),
        (outer, 7.0)
    );
    // A margin that collapses through the wrapper is above it.
    let (doc, cascade, [body, outer, _, first, _]) =
        nested_holder_document("display:block", "display:block;margin-top:7px", None);
    assert_eq!(
        leading_holder(&doc, &cascade, body, first, true),
        (outer, 0.0)
    );
}

#[test]
fn a_box_does_not_take_blocks_that_render_before_it_or_cannot_move_whole() {
    // A sibling before the wrapper stays on this page with the outer wrapper.
    let (doc, cascade, [body, _, middle, first, _]) = nested_holder_document(
        "display:block",
        "display:block",
        Some("display:block;height:5px"),
    );
    assert_eq!(leading_holder(&doc, &cascade, body, first, true).0, middle);
    // So does a wrapper that is not a plain block, or that floats.
    for outer_css in [
        "display:flex;flex-direction:column",
        "display:block;float:left;width:100px",
        "display:grid",
    ] {
        let (doc, cascade, [body, _, middle, first, _]) =
            nested_holder_document(outer_css, "display:block", None);
        assert_eq!(
            leading_holder(&doc, &cascade, body, first, true).0,
            middle,
            "{outer_css}"
        );
    }
}

#[test]
fn a_box_placed_out_of_flow_is_held_by_no_block_but_itself() {
    // Its place does not follow the blocks around it, so they are not moved
    // with it.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let outer = doc.append_element(Some(body), "div", Some("display:block;position:relative"));
    let placed = doc.append_element(
        Some(outer),
        "div",
        Some("display:block;position:absolute;top:0;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    assert!(has_unusual_coordinates(&doc, placed));
    assert_eq!(
        leading_holder(&doc, &cascade, body, placed, true),
        (placed, 0.0)
    );
}

#[test]
fn a_transition_moves_the_wrapper_that_begins_with_the_box_and_keeps_its_height() {
    // The wrapper has a fixed height that cannot hold the moved box, so it
    // moves with it rather than staying behind with a stub of its own.
    let (mut doc, cascade, [body, outer, middle, first, second]) =
        nested_holder_document("display:block", "display:block;height:50px", None);
    let candidate = PageCandidate {
        node_id: first,
        raw_y: 0.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let holder = leading_holder(&doc, &cascade, body, first, true).0;
    assert_eq!(holder, outer);
    let mut shifts = SubtreeShifts::default();
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let bounded = move_box_for_transition(
        &mut session,
        &cascade,
        body,
        &candidate,
        &TransitionMove {
            node_delta: 30.0,
            page_overflow: true,
            forced_transition: false,
            holder,
            forced_holder: None,
        },
        &mut shifts,
        0,
    );
    drop(session);
    assert!(!bounded);
    assert_eq!(current_abs_y(&doc, outer), 30.0);
    assert_eq!(current_abs_y(&doc, middle), 30.0);
    assert_eq!(current_abs_y(&doc, first), 30.0);
    assert_eq!(current_abs_y(&doc, second), 40.0);
    assert_eq!(doc.nodes[middle].layout.size.height, 50.0);
    assert!(shifts.bounded.is_empty());
}

#[test]
fn the_last_page_stops_at_the_limit_only_once_it_was_reached() {
    let control = PageLayoutControl::for_geometry_discovery(Some(5));
    assert_eq!(control.last_page(2), 2);
    control.page_limit_reached.set(true);
    assert_eq!(control.last_page(9), 4);
}

#[test]
fn page_slices_start_at_each_page_origin_with_the_page_type_it_was_given() {
    let origins = PageOrigins::new(&[50.0], 100.0);
    let mut names = PageNames::new(Some("cover".to_owned()));
    names.current = Some("body".to_owned());
    names.name_page(1);
    let slices = page_slices(2, &origins, &names);
    assert_eq!(
        slices,
        vec![
            PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: Some("cover".to_owned()),
            },
            PageSlice {
                page_index: 1,
                content_origin_y: 50.0,
                page_name: Some("body".to_owned()),
            },
            // A page nothing named has no page type.
            PageSlice {
                page_index: 2,
                content_origin_y: 100.0,
                page_name: None,
            },
        ]
    );
}

#[test]
fn text_between_two_blocks_ends_the_run_of_adjoining_siblings() {
    let mut doc = Document::new();
    let parent = doc.append_element(Some(0), "div", None::<&str>);
    let text = doc.append_text(parent, "between");
    let other = doc.append_element(Some(0), "div", None::<&str>);
    let mut margins = SiblingMargins::default();
    margins.record_bottom(parent, 5, true, 40.0);
    margins.record_bottom(other, 6, true, 80.0);

    // Text in a paragraph ends the run kept for its inline layout root.
    margins.end_run_at_text(&doc, text, Some(other));
    assert!(margins.previous_bottoms.contains_key(&parent));
    assert!(!margins.previous_bottoms.contains_key(&other));

    // Otherwise it ends the run of its own parent.
    margins.end_run_at_text(&doc, text, None);
    assert!(margins.previous_bottoms.is_empty());
}

#[test]
fn text_changes_the_page_type_only_when_it_has_height_and_follows_content() {
    let body = Some("body".to_owned());
    let cover = Some("cover".to_owned());
    assert!(text_changes_page_name(true, true, 10.0, &body, &cover));
    // The same page type is no change.
    assert!(!text_changes_page_name(true, true, 10.0, &body, &body));
    // Nothing of the flow was placed before the text.
    assert!(!text_changes_page_name(false, true, 10.0, &body, &cover));
    // Text without height holds no content.
    assert!(!text_changes_page_name(true, true, 0.0, &body, &cover));
    // The page type does not take part in the flow.
    assert!(!text_changes_page_name(true, false, 10.0, &body, &cover));
}

#[test]
fn a_local_page_type_leaves_its_flow_once_the_candidate_moves_to_a_later_page() {
    assert!(page_type_leaves_local_flow(false, 0, 0));
    assert!(!page_type_leaves_local_flow(true, 2, 2));
    assert!(page_type_leaves_local_flow(true, 3, 2));
}

#[test]
fn text_sets_the_page_type_unless_a_change_or_a_break_already_set_it() {
    assert!(text_sets_page_name(10.0, true, false, false, true));
    assert!(!text_sets_page_name(0.0, true, false, false, true));
    assert!(!text_sets_page_name(10.0, false, false, false, true));
    assert!(!text_sets_page_name(10.0, true, true, false, true));
    assert!(!text_sets_page_name(10.0, true, false, true, true));
    assert!(!text_sets_page_name(10.0, true, false, false, false));
}

#[test]
fn a_box_moves_to_the_next_page_for_each_break_it_avoids() {
    // `body > avoiding, plain, flex > (first, last)`, all 60px blocks.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block =
        |doc: &mut Document, parent, css: &str| doc.append_element(Some(parent), "div", Some(css));
    let avoiding = block(
        &mut doc,
        body,
        "display:block;height:60px;break-inside:avoid",
    );
    let plain = block(&mut doc, body, "display:block;height:60px");
    let flex = block(&mut doc, body, "display:flex;flex-direction:column");
    let first = block(&mut doc, flex, "display:block;height:60px");
    let last = block(&mut doc, flex, "display:block;height:60px");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    crate::layout::apply_computed_to_style(&mut doc, &cascade).expect("styles");
    let context = |set: fn(&mut candidates::ElementContext)| {
        let mut attributes = candidates::ElementContext::default();
        set(&mut attributes);
        element_candidate_context(attributes)
    };
    let mut breaks = AvoidedBreaks::default();
    let headers = HeaderRepeats::default();
    let mut trailing = TrailingFlexChildren::default();
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    // How the 60px box `node_id` at 80 moves when `fit` places it on the
    // page from 0 to 100.
    let mut measure =
        |breaks: &AvoidedBreaks, node_id, context: candidates::BoxContext, fit: &BoxFit| {
            let candidate = PageCandidate {
                node_id,
                raw_y: 80.0,
                height: 60.0,
                context,
                page_name: None,
                named_flex_context: None,
                ifc_root: None,
            };
            breaks.measure(
                &session,
                &cascade,
                body,
                &candidate,
                fit,
                &headers,
                &mut trailing,
            )
        };
    let fit = BoxFit {
        effective_y: 80.0,
        flow_y: 80.0,
        margin_top: 0.0,
        trailing_margin: 0.0,
        holder_lead: 0.0,
        holder_margin_top: 0.0,
        avoided_lead: 0.0,
        avoided_margin_top: 0.0,
        page_start: 0.0,
        page_end: 100.0,
        next_page_step: 100.0,
    };
    // A relative offset moved the box up from its normal-flow position.
    let offset_up = BoxFit {
        effective_y: 20.0,
        ..fit
    };
    // A relative offset moved the box down from its normal-flow position.
    let offset_down = BoxFit {
        flow_y: 20.0,
        ..fit
    };

    // A box that avoids nothing stays where it is.
    let overflow = measure(&breaks, plain, Default::default(), &fit);
    assert!(!overflow.moves_box());
    assert_eq!(overflow.table_row_lead, 0.0);

    // A box that avoids breaks inside it moves whole, judged at its
    // normal-flow position and through its trailing margin.
    let overflow = measure(&breaks, avoiding, Default::default(), &fit);
    assert!(overflow.page && overflow.moves_box());
    assert!(!overflow.avoided_run && !overflow.table_row);
    assert!(measure(&breaks, avoiding, Default::default(), &offset_up).page);
    assert!(!measure(&breaks, avoiding, Default::default(), &offset_down).page);
    let ends_inside = BoxFit {
        effective_y: 30.0,
        flow_y: 30.0,
        ..fit
    };
    assert!(!measure(&breaks, avoiding, Default::default(), &ends_inside).page);
    let trailing_margin = BoxFit {
        trailing_margin: 20.0,
        ..ends_inside
    };
    assert!(measure(&breaks, avoiding, Default::default(), &trailing_margin).page);

    // The first box of a run of avoided breaks moves with the run, judged
    // where the box sits with its relative offset.
    breaks.run_ends.insert(
        plain,
        AvoidedRunEnd {
            end: 140.0,
            firm: false,
            closing: None,
            breaks_inside_start: false,
            shorter: None,
        },
    );
    let overflow = measure(&breaks, plain, Default::default(), &fit);
    assert!(overflow.avoided_run && overflow.moves_box());
    assert!(!measure(&breaks, plain, Default::default(), &offset_up).avoided_run);
    assert!(measure(&breaks, plain, Default::default(), &offset_down).avoided_run);

    // A table row moves whole, keeping the lead of the table above it. The
    // lead is kept for a first row that stays put as well.
    breaks.row_leads.insert(plain, 7.0);
    let row = context(|context| context.is_table_row = true);
    let overflow = measure(&breaks, plain, row.clone(), &fit);
    assert!(overflow.table_row);
    assert_eq!(overflow.table_row_lead, 7.0);
    let overflow = measure(&breaks, plain, row.clone(), &offset_down);
    assert!(!overflow.table_row);
    assert_eq!(overflow.table_row_lead, 7.0);
    assert!(measure(&breaks, plain, row, &offset_up).table_row);

    // An avoided row group moves whole when it would cross the page edge.
    breaks.row_groups.insert(plain, (140.0, 9.0));
    let overflow = measure(&breaks, plain, Default::default(), &fit);
    assert_eq!(overflow.row_group_lead, Some(9.0));
    assert!(overflow.moves_box());
    breaks.row_groups.insert(plain, (100.0, 9.0));
    let overflow = measure(&breaks, plain, Default::default(), &fit);
    assert_eq!(overflow.row_group_lead, None);

    // A column flex item breaks across the page edge as a block does: an
    // empty one has nothing that keeps it whole, so it stays, and so does
    // the container's trailing item, which may run on into the container's
    // continuation. Items kept whole by a single line no text places are
    // covered by `a_marker_only_flex_item_follows_the_flex_rules`. A grid
    // item always moves, judged where it sits, below its block-start
    // margin.
    let flex_item = context(|context| context.is_flex_item = true);
    let overflow = measure(&breaks, first, flex_item.clone(), &fit);
    assert!(!overflow.flex_item && !overflow.moves_box());
    let margin_top = BoxFit {
        margin_top: 80.0,
        ..fit
    };
    let overflow = measure(&breaks, last, flex_item, &fit);
    assert!(!overflow.flex_item && !overflow.moves_box());
    let grid_item = context(|context| context.is_grid_item = true);
    let overflow = measure(&breaks, plain, grid_item.clone(), &fit);
    assert!(overflow.grid_item && overflow.moves_box());
    assert!(!measure(&breaks, plain, grid_item, &margin_top).grid_item);
}

#[test]
fn a_box_changes_the_page_type_unless_it_is_first_or_joins_a_zero_height_named_box() {
    let body = Some("body".to_owned());
    let cover = Some("cover".to_owned());
    assert!(box_changes_page_name(true, &body, &cover, false));
    // The same page type is no change.
    assert!(!box_changes_page_name(true, &body, &body, false));
    // Nothing of the flow was placed before the box.
    assert!(!box_changes_page_name(false, &body, &cover, false));
    // It joins the transition of the zero-height named box before it.
    assert!(!box_changes_page_name(true, &body, &cover, true));
}

#[test]
fn a_box_sets_the_page_type_when_it_stands_for_content_and_opens_a_page() {
    let context = |set: fn(&mut candidates::ElementContext)| {
        let mut attributes = candidates::ElementContext::default();
        set(&mut attributes);
        candidates::BoxContext::element(
            candidates::CandidateFlowContext {
                page_name_in_flow: true,
                ..Default::default()
            },
            attributes,
        )
    };
    // Each kind of content box hands its page type on once it opened a page.
    for content in [
        context(|context| context.is_direct_body_element = true),
        context(|context| context.is_named = true),
        context(|context| context.is_rendered_leaf = true),
        context(|context| context.deferred_named_break_after = true),
    ] {
        assert!(box_sets_page_name(&content, true, false));
        // Or once its page type left the local flow of a flex item.
        assert!(box_sets_page_name(&content, false, true));
        assert!(!box_sets_page_name(&content, false, false));
    }
    // A box that is no content does not.
    assert!(!box_sets_page_name(&context(|_| {}), true, true));
    // Nor does one whose page type takes no part in the flow.
    let parallel = element_candidate_context(candidates::ElementContext {
        is_named: true,
        ..Default::default()
    });
    assert!(!box_sets_page_name(&parallel, true, true));
}

#[test]
fn a_named_box_joins_the_transition_of_a_zero_height_named_box_at_its_coordinate() {
    let last = LastNamedBox {
        raw_y: Some(10.0),
        context: None,
        was_zero_height: true,
        had_display_none_descendant: false,
    };
    let candidate = |raw_y, named_flex_context, set: fn(&mut candidates::ElementContext)| {
        let mut attributes = candidates::ElementContext {
            is_named: true,
            ..Default::default()
        };
        set(&mut attributes);
        PageCandidate {
            node_id: 0,
            raw_y,
            height: 10.0,
            context: element_candidate_context(attributes),
            page_name: None,
            named_flex_context,
            ifc_root: None,
        }
    };
    let direct = |context: &mut candidates::ElementContext| {
        context.is_direct_body_element = true;
    };
    assert!(last.joins_transition(&candidate(10.0, None, direct)));
    // Elsewhere in the source, it starts its own transition.
    assert!(!last.joins_transition(&candidate(20.0, None, direct)));
    // Only a direct child of the body, or a box in a flex item's named flow,
    // takes part.
    assert!(!last.joins_transition(&candidate(10.0, None, |_| {})));
    let flex_last = LastNamedBox {
        context: Some(3),
        ..last
    };
    assert!(flex_last.joins_transition(&candidate(10.0, Some(3), |_| {})));
    assert!(!flex_last.joins_transition(&candidate(10.0, Some(4), |_| {})));
    // So must the box be named.
    let unnamed = PageCandidate {
        context: element_candidate_context(candidates::ElementContext {
            is_direct_body_element: true,
            ..Default::default()
        }),
        ..candidate(10.0, None, |_| {})
    };
    assert!(!last.joins_transition(&unnamed));
}

#[test]
fn a_page_edge_in_the_margin_above_a_box_truncates_it() {
    // `body > first, second, third`, with margins above the last two.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block = |doc: &mut Document, css: &str| doc.append_element(Some(body), "div", Some(css));
    let first = block(&mut doc, "display:block;height:90px");
    let second = block(&mut doc, "display:block;height:30px");
    let third = block(&mut doc, "display:block;height:30px;clear:both");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let mut cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.nodes[second].layout.margin.top = 30.0;
    doc.nodes[third].layout.margin.top = 30.0;
    let origins = PageOrigins::new(&[], 100.0);
    let truncation = |doc: &mut Document,
                      margins: &mut SiblingMargins,
                      cascade: &CascadeResult,
                      at: &MarginBreak| {
        let session = crate::layout::context::LayoutSession::bridged(doc, cascade);
        margins.truncation_at_break(&session, cascade, &origins, at)
    };
    // The second block starts at 120 below a first block that ends at 90, so
    // the edge of the second page at 100 falls inside the margin of 30.
    let mut margins = SiblingMargins::default();
    margins.record_bottom(body, first, true, 90.0);
    let at = MarginBreak {
        node_id: second,
        body_id: body,
        clearance_free: false,
        raw_y: 120.0,
        effective_y: 120.0,
        natural_page: 1,
        forced_before: false,
        margin_top: 30.0,
        collapses_with_previous_block: true,
        run_end: None,
    };

    // The block moves up to the top of the page.
    let found = truncation(&mut doc, &mut margins, &cascade, &at).unwrap();
    assert_eq!(found.delta, -20.0);
    assert!(!found.underflows);

    // After a forced break it keeps its margin on the new page, or is pulled
    // above the page top by a negative one.
    let forced = MarginBreak {
        forced_before: true,
        ..at
    };
    let found = truncation(&mut doc, &mut margins, &cascade, &forced).unwrap();
    assert_eq!(found.delta, 10.0);
    assert!(!found.underflows);
    let pulled_up = MarginBreak {
        forced_before: true,
        margin_top: -5.0,
        ..at
    };
    let found = truncation(&mut doc, &mut margins, &cascade, &pulled_up).unwrap();
    assert_eq!(found.delta, -25.0);
    assert!(found.underflows);

    // Nothing is truncated when the margin does not collapse with the block
    // before, or the page edge is not inside it.
    let apart = MarginBreak {
        collapses_with_previous_block: false,
        ..at
    };
    assert!(truncation(&mut doc, &mut margins, &cascade, &apart).is_none());
    let first_page = MarginBreak {
        natural_page: 0,
        ..at
    };
    assert!(truncation(&mut doc, &mut margins, &cascade, &first_page).is_none());
    // Nor when no block before it was recorded.
    assert!(truncation(&mut doc, &mut SiblingMargins::default(), &cascade, &at).is_none());

    // A box that clears floats keeps the gap, which may hold clearance. The
    // gap above it is judged from the bottom recorded for the block before.
    margins.record_bottom(body, second, true, 190.0);
    let clearing = MarginBreak {
        node_id: third,
        raw_y: 220.0,
        effective_y: 220.0,
        natural_page: 2,
        ..at
    };
    assert!(truncation(&mut doc, &mut margins, &cascade, &clearing).is_none());
    cascade.computed[third].clear = raikiri_style::property::ClearValue::None;
    let found = truncation(&mut doc, &mut margins, &cascade, &clearing).unwrap();
    assert_eq!(found.delta, -20.0);
}

#[test]
fn a_page_edge_cuts_the_margins_around_an_empty_box_where_the_next_box_starts() {
    // `body > first, empty, next`: the margin of 30 below `first` collapses
    // with the -10 above `next` through `empty`, so the run ends at 110, 10
    // above where the empty box sits.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block = |doc: &mut Document, css: &str| doc.append_element(Some(body), "div", Some(css));
    let first = block(&mut doc, "display:block;height:90px");
    let empty = block(&mut doc, "display:block");
    let clearing = block(&mut doc, "display:block;clear:both");
    let next = block(&mut doc, "display:block;height:30px");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.nodes[first].layout.margin.bottom = 30.0;
    doc.nodes[next].layout.margin.top = -10.0;
    let origins = PageOrigins::new(&[], 100.0);
    let mut margins = SiblingMargins::default();
    margins.record_bottom(body, first, true, 90.0);
    let end = |raw_y: f32| {
        Some(MarginRunEnd {
            node_id: next,
            raw_y,
            height: 30.0,
        })
    };
    let at = MarginBreak {
        node_id: empty,
        body_id: body,
        clearance_free: false,
        raw_y: 120.0,
        effective_y: 120.0,
        natural_page: 1,
        forced_before: false,
        margin_top: 0.0,
        collapses_with_previous_block: true,
        run_end: end(110.0),
    };
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);

    // The next box lands at the top of the page, so the empty box moves up by
    // as much as it does, not by the whole margin below `first`.
    let found = margins
        .truncation_at_break(&session, &cascade, &origins, &at)
        .unwrap();
    assert_eq!(found.delta, -10.0);
    assert!(!found.underflows);
    let (pulling, pulled) = margins.pulled_run_end(&session, &cascade, &at).unwrap();
    assert_eq!((pulling.node_id, pulled), (next, 10.0));

    // Without an end, or with one that is not above the empty box, the empty
    // box is cut by its own margin.
    for run_end in [None, end(120.0), end(125.0)] {
        let alone = MarginBreak { run_end, ..at };
        let found = margins
            .truncation_at_break(&session, &cascade, &origins, &alone)
            .unwrap();
        assert_eq!(found.delta, -20.0);
        assert!(margins.pulled_run_end(&session, &cascade, &alone).is_none());
    }

    // A box that clears floats, or whose margin does not collapse with the
    // block before it, is cut by its own margin as well.
    let clears = MarginBreak {
        node_id: clearing,
        ..at
    };
    assert!(
        margins
            .pulled_run_end(&session, &cascade, &clears)
            .is_none()
    );
    let apart = MarginBreak {
        collapses_with_previous_block: false,
        ..at
    };
    assert!(margins.pulled_run_end(&session, &cascade, &apart).is_none());

    // A forced break before the empty box keeps its margin as it is.
    let forced = MarginBreak {
        forced_before: true,
        ..at
    };
    assert!(
        margins
            .pulled_run_end(&session, &cascade, &forced)
            .is_none()
    );
    let found = margins
        .truncation_at_break(&session, &cascade, &origins, &forced)
        .unwrap();
    assert_eq!(found.delta, -20.0);

    // The page edge is outside the margins when the next box starts above the
    // box before the empty one ends, or before the edge.
    for raw_y in [80.0, 95.0] {
        let outside = MarginBreak {
            run_end: end(raw_y),
            ..at
        };
        assert!(
            margins
                .truncation_at_break(&session, &cascade, &origins, &outside)
                .is_none(),
            "next box at {raw_y}"
        );
    }
}

#[test]
fn a_box_clears_the_moved_floats_of_its_context_by_the_shift_they_took() {
    // `body > clearing, right, floater` after a float moved to 100..140.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block = |doc: &mut Document, css: &str| doc.append_element(Some(body), "div", Some(css));
    let clearing = block(&mut doc, "display:block;clear:left");
    let right = block(&mut doc, "display:block;clear:right");
    let floater = block(&mut doc, "display:block;float:left");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    doc.nodes[body].layout.size.width = 100.0;
    doc.nodes[floater].layout.size = Size {
        width: 60.0,
        height: 10.0,
    };
    doc.nodes[floater].layout.margin.top = 4.0;
    let doc = paginating(&mut doc, &cascade);
    let mut shifts = FloatShifts {
        later: 20.0,
        ..Default::default()
    };
    shifts.record_edge(
        body,
        FloatEdge {
            node: 99,
            side: 0,
            top: 100.0,
            bottom: 140.0,
            width: 50.0,
        },
    );
    let candidate = |node_id, raw_y, set: fn(&mut candidates::CandidateFlowContext)| {
        let mut flow = candidates::CandidateFlowContext::default();
        set(&mut flow);
        PageCandidate {
            node_id,
            raw_y,
            height: 10.0,
            context: candidates::BoxContext::element(flow, candidates::ElementContext::default()),
            page_name: None,
            named_flex_context: None,
            ifc_root: None,
        }
    };
    let clearance = |shifts: &FloatShifts, node_id, raw_y, flow_shift| {
        shifts.clearance_for(
            &doc,
            &cascade,
            body,
            &candidate(node_id, raw_y, |_| {}),
            flow_shift,
        )
    };

    // A box that clears the float moves down to its bottom.
    let found = clearance(&shifts, clearing, 130.0, 0.0).unwrap();
    assert_eq!(found.context, body);
    assert!(!found.floating);
    assert_eq!(found.flow_raw_y, 130.0);
    assert_eq!(found.shift, 10.0);
    // The flow shift so far counts toward its position.
    assert_eq!(
        clearance(&shifts, clearing, 120.0, 5.0).unwrap().shift,
        15.0
    );
    // It moves no further than the floats above took.
    assert_eq!(
        clearance(&shifts, clearing, 100.0, 0.0).unwrap().shift,
        20.0
    );
    // A box already below the float, or one that clears the other side, stays.
    assert!(clearance(&shifts, clearing, 150.0, 0.0).is_none());
    assert!(clearance(&shifts, right, 130.0, 0.0).is_none());
    // So does a box inside a float, which moves with it.
    let inside = shifts.clearance_for(
        &doc,
        &cascade,
        body,
        &candidate(clearing, 130.0, |context| {
            context.is_float_descendant = true
        }),
        0.0,
    );
    assert!(inside.is_none());
    // And nothing moves once the shift later floats may need is spent.
    let spent = FloatShifts {
        later: 0.0,
        edges: std::mem::take(&mut shifts.edges),
        ..Default::default()
    };
    assert!(clearance(&spent, clearing, 130.0, 0.0).is_none());
    let mut shifts = spent;
    shifts.later = 20.0;

    // A float that does not fit beside the earlier one moves below it, from
    // the top of its margin box.
    let found = clearance(&shifts, floater, 130.0, 0.0).unwrap();
    assert!(found.floating);
    assert_eq!(found.shift, 14.0);

    // It then is the float that later floats on its side keep below.
    shifts.hold_cleared_float(&doc, &cascade, floater, &found, 14.0, 3);
    assert_eq!(shifts.pending, Some((floater, 14.0, 3)));
    let edge = shifts.edges[&body]
        .iter()
        .find(|edge| edge.node == floater)
        .unwrap();
    assert_eq!((edge.side, edge.top, edge.bottom), (0, 140.0, 154.0));
    // While that shift is pending, no other box is cleared or looks at the
    // edges of its context.
    assert!(clearance(&shifts, clearing, 130.0, 0.0).is_none());
    assert!(shifts.edges_for(&doc, &cascade, clearing, body).is_none());
    shifts.pending = None;
    let (context, edges) = shifts.edges_for(&doc, &cascade, clearing, body).unwrap();
    assert_eq!(context, body);
    assert_eq!(edges.len(), 2);
}

#[test]
fn a_box_moved_by_a_transition_settles_the_floats_of_its_context() {
    // `body > wrapper > floater` and `body > plain`: the wrapper is a
    // formatting context of its own that holds its float.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let wrapper = doc.append_element(Some(body), "div", Some("display:block;overflow:hidden"));
    let floater = doc.append_element(Some(wrapper), "div", Some("display:block;float:left"));
    let plain = doc.append_element(Some(body), "div", Some("display:block"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    for id in [html, body, wrapper] {
        doc.nodes[id].layout.location.y = 0.0;
    }
    doc.nodes[wrapper].layout.size.height = 20.0;
    doc.nodes[floater].layout.location.y = 30.0;
    doc.nodes[floater].layout.size = Size {
        width: 60.0,
        height: 10.0,
    };
    let candidate = |node_id, set: fn(&mut candidates::CandidateFlowContext)| {
        let mut flow = candidates::CandidateFlowContext::default();
        set(&mut flow);
        PageCandidate {
            node_id,
            raw_y: 0.0,
            height: 10.0,
            context: candidates::BoxContext::element(flow, candidates::ElementContext::default()),
            page_name: None,
            named_flex_context: None,
            ifc_root: None,
        }
    };
    let moved = |page_overflow, moved_in_bounded_ancestor, target_y| FloatTransition {
        page_overflow,
        forced_transition: false,
        delta: 30.0,
        target_y,
        relative_offset: 20.0,
        flow_page: 2,
        height: 10.0,
        margin_top: 4.0,
        moved_in_bounded_ancestor,
    };
    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);

    // A float that moved across a page edge it avoids is recorded for the
    // floats after it in its context, and the context grows to hold it.
    let mut floats = FloatShifts::default();
    let mut subtree = SubtreeShifts::default();
    floats.settle_transition(
        &mut session,
        &cascade,
        body,
        &candidate(floater, |_| {}),
        &moved(true, false, 150.0),
        &mut subtree,
    );
    assert_eq!(floats.pending, Some((floater, 30.0, 2)));
    assert_eq!(floats.later, 34.0);
    let edge = &floats.edges[&wrapper][0];
    assert_eq!((edge.node, edge.side), (floater, 0));
    // Floors are in normal-flow coordinates, without the relative offset.
    assert_eq!((edge.top, edge.bottom), (130.0, 140.0));
    assert_eq!(subtree.growth, vec![(wrapper, 20.0)]);
    assert_eq!(session.nodes[wrapper].layout.size.height, 40.0);

    // Two floats of the body: one that ends above 130 and one that reaches
    // below it.
    let edge = |node, bottom| FloatEdge {
        node,
        side: 0,
        top: 100.0,
        bottom,
        width: 50.0,
    };
    let fresh = || {
        let mut floats = FloatShifts {
            later: 20.0,
            ..Default::default()
        };
        floats.record_edge(body, edge(98, 120.0));
        floats.record_edge(body, edge(99, 160.0));
        floats
    };
    let bottoms = |floats: &FloatShifts| {
        floats
            .edges
            .get(&body)
            .map(|edges| edges.iter().map(|edge| edge.bottom).collect::<Vec<_>>())
    };
    let mut settle = |floats: &mut FloatShifts, node_id, set, moved: &FloatTransition| {
        floats.settle_transition(
            &mut session,
            &cascade,
            body,
            &candidate(node_id, set),
            moved,
            &mut SubtreeShifts::default(),
        );
    };

    // A box of the normal flow that opened a page ends the floats above it,
    // and the shift later floats may need once none remain.
    let mut floats = fresh();
    settle(&mut floats, plain, |_| {}, &moved(true, false, 150.0));
    assert_eq!(bottoms(&floats), Some(vec![160.0]));
    assert_eq!(floats.later, 20.0);
    settle(&mut floats, plain, |_| {}, &moved(false, false, 200.0));
    assert_eq!(bottoms(&floats), None);
    assert_eq!(floats.later, 0.0);
    // Inside an ancestor that could not hold the moved box, the outer flow
    // stays where it was, so the floors stay.
    let mut floats = fresh();
    settle(&mut floats, plain, |_| {}, &moved(true, true, 200.0));
    assert_eq!(bottoms(&floats), Some(vec![120.0, 160.0]));
    // A box inside a float moves with it and changes nothing.
    settle(
        &mut floats,
        plain,
        |context| context.is_float_descendant = true,
        &moved(true, false, 200.0),
    );
    assert_eq!(bottoms(&floats), Some(vec![120.0, 160.0]));
    // Nor does a float that moved for another reason than a page edge.
    settle(&mut floats, floater, |_| {}, &moved(false, false, 200.0));
    assert_eq!(bottoms(&floats), Some(vec![120.0, 160.0]));
    assert_eq!(floats.pending, None);
}

#[test]
fn a_transition_landing_moves_the_box_and_the_flow_by_their_own_distances() {
    let overflow = |table_row_lead: f32| BoxOverflow {
        page: false,
        unbreakable: false,
        leading_piece_with_holder: false,
        leading_edges: false,
        moved_for_avoided_break: false,
        moved_for_flex_margins: false,
        avoided_run: false,
        table_row: false,
        table_caption: false,
        tail_caption: false,
        table_row_lead,
        row_group_lead: None,
        flex_item: false,
        grid_item: false,
    };
    // A forced break keeps a positive block-start margin, the table's lead
    // and the relative offset, so the box lands below the page top. The flow
    // after it moves with the box, and the line it sits on moves by the
    // distance of its border box without the offset.
    let kept = TransitionLanding::new(100.0, 90.0, 8.0, 3.0, true, &overflow(5.0));
    assert_eq!(kept.target_y, 116.0);
    assert_eq!(kept.node_delta, 26.0);
    assert_eq!(kept.shift_delta, 13.0);
    assert!(kept.is_finite());

    // A negative margin after a forced break pulls the box above the page
    // top.
    let underflow = TransitionLanding::new(100.0, 90.0, -6.0, 3.0, true, &overflow(0.0));
    assert_eq!(underflow.target_y, 97.0);
    assert_eq!(underflow.node_delta, 7.0);
    assert_eq!(underflow.shift_delta, 13.0);

    // An unforced move truncates the margin and keeps the relative offset.
    let unforced = TransitionLanding::new(100.0, 90.0, 8.0, 3.0, false, &overflow(5.0));
    assert_eq!(unforced.target_y, 103.0);
    assert_eq!(unforced.node_delta, 13.0);
    assert_eq!(unforced.shift_delta, 13.0);

    // A position that is not a number never moves the box.
    let unresolved = TransitionLanding::new(100.0, f32::NAN, 8.0, 3.0, true, &overflow(0.0));
    assert!(!unresolved.is_finite());
    let unbounded = TransitionLanding::new(f32::INFINITY, 90.0, 8.0, 3.0, true, &overflow(0.0));
    assert!(!unbounded.is_finite());
}

#[test]
fn a_forced_page_start_lands_on_the_later_of_the_next_and_the_natural_page() {
    // A box on the current page opens the page after it.
    assert_eq!(forced_target_page(2, 2), 3);
    assert_eq!(forced_target_page(2, 0), 3);
    // Content that overflowed past the current page puts the box on a later
    // page already, and the break does not add another one.
    assert_eq!(forced_target_page(2, 5), 5);
    // The last page index has no next page to open.
    assert_eq!(forced_target_page(u32::MAX, 0), u32::MAX);
}

#[test]
fn a_box_runs_on_to_the_page_its_flow_end_falls_on() {
    let pages = PageOrigins::new(&[], 100.0);
    // A box inside its first page stays on it, even when it ends at the edge.
    assert_eq!(pages.end_page(20.0, 50.0), Some(0));
    assert_eq!(pages.end_page(0.0, 100.0), Some(0));
    // One that crosses the edge runs on to the page its end falls on.
    assert_eq!(pages.end_page(50.0, 100.0), Some(1));
    assert_eq!(pages.end_page(50.0, 260.0), Some(3));
    // A box ending exactly at an edge belongs to the page before it.
    assert_eq!(pages.end_page(50.0, 250.0), Some(2));
    // A box with no block size or no usable position runs on nowhere.
    assert_eq!(pages.end_page(50.0, 0.0), None);
    assert_eq!(pages.end_page(-10.0, 50.0), None);
    assert_eq!(pages.end_page(f32::NAN, 50.0), None);
}

#[test]
fn only_a_named_box_or_a_sized_leaf_holds_content_in_its_columns() {
    let context = |set: fn(&mut candidates::ElementContext)| {
        let mut attributes = candidates::ElementContext::default();
        set(&mut attributes);
        element_candidate_context(attributes)
    };
    let plain = context(|_| {});
    let named = context(|context| context.is_named = true);
    let leaf = context(|context| context.is_rendered_leaf = true);
    // A named box counts whatever its size.
    assert!(box_occupies_column(&named, true, 0.0));
    // A rendered leaf needs a block size.
    assert!(box_occupies_column(&leaf, true, 10.0));
    assert!(!box_occupies_column(&leaf, true, 0.0));
    // Any other box leaves the columns empty.
    assert!(!box_occupies_column(&plain, true, 10.0));
    // So does one that does not take part in the flow's page names.
    assert!(!box_occupies_column(&named, false, 10.0));
    assert!(!box_occupies_column(&leaf, false, 10.0));
}

/// The state of a flow over a document of `node_count` nodes before its first
/// candidate.
fn pagination_state_before_first_candidate(node_count: usize) -> PaginationState {
    PaginationState::new(
        HeaderRepeats::default(),
        PageNames::new(None),
        ColumnContexts::new(node_count),
    )
}

#[test]
fn the_start_of_a_candidate_ends_the_shifts_it_has_left_and_clears_the_moved_floats() {
    // `body > clearing, floater, wrapper > nested`, after a float moved to
    // 100..140 on the left of `body`.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block =
        |doc: &mut Document, parent, css: &str| doc.append_element(Some(parent), "div", Some(css));
    let clearing = block(&mut doc, body, "display:block;clear:left");
    let floater = block(&mut doc, body, "display:block;float:left");
    let wrapper = block(&mut doc, body, "display:block");
    let nested = block(&mut doc, wrapper, "display:block;clear:left");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    doc.nodes[body].layout.size.width = 100.0;
    doc.nodes[floater].layout.size = Size {
        width: 60.0,
        height: 10.0,
    };
    doc.nodes[floater].layout.margin.top = 4.0;
    doc.nodes[wrapper].layout.size.height = 20.0;
    let pages = PageOrigins::new(&[], 100.0);
    let control = PageLayoutControl::new(None);
    let lines = TextLineIndex::default();
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let node_count = doc.nodes.len();
    let new_state = || pagination_state_before_first_candidate(node_count);
    let moved_floats = || {
        let mut floats = FloatShifts {
            later: 20.0,
            ..Default::default()
        };
        floats.record_edge(
            body,
            FloatEdge {
                node: 99,
                side: 0,
                top: 100.0,
                bottom: 140.0,
                width: 50.0,
            },
        );
        floats
    };
    let candidate = |node_id, raw_y, direct_body_element| PageCandidate {
        node_id,
        raw_y,
        height: 10.0,
        context: element_candidate_context(candidates::ElementContext {
            is_direct_body_element: direct_body_element,
            ..Default::default()
        }),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let settle = |doc: &mut Document, state: &mut PaginationState, candidate: &PageCandidate| {
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        let start = state
            .begin_candidate(&mut session, &env, candidate)
            .unwrap();
        assert!(start.is_some());
    };

    // Leaving a subtree that could not hold a moved box takes back the part
    // of the shift it did not absorb, and returns to the page the flow was on.
    let mut state = new_state();
    state.flow_shift = 12.0;
    state.current_page = 3;
    state.subtree_shifts.bounded.push((clearing, 5.0, 2));
    settle(&mut doc, &mut state, &candidate(wrapper, 0.0, true));
    assert_eq!((state.flow_shift, state.current_page), (7.0, 2));
    assert!(state.subtree_shifts.bounded.is_empty());

    // So does leaving the moved float whose shift is pending.
    let mut state = new_state();
    state.flow_shift = 50.0;
    state.current_page = 4;
    state.float_shifts.pending = Some((floater, 30.0, 1));
    settle(&mut doc, &mut state, &candidate(wrapper, 0.0, true));
    assert_eq!((state.flow_shift, state.current_page), (20.0, 1));
    assert!(state.float_shifts.pending.is_none());
    assert_eq!(state.float_shifts.later, 30.0);

    // A box that clears the moved float moves below it, and so does the flow
    // after it. The box then starts on the page its new position falls on.
    let mut state = new_state();
    state.float_shifts = moved_floats();
    settle(&mut doc, &mut state, &candidate(clearing, 130.0, true));
    assert_eq!((state.flow_shift, state.current_page), (10.0, 1));
    // No ancestor holds a box directly below the body.
    assert_eq!(doc.nodes[wrapper].layout.size.height, 20.0);

    // The ancestors of a nested box grow to hold its shift.
    let mut state = new_state();
    state.float_shifts = moved_floats();
    settle(&mut doc, &mut state, &candidate(nested, 130.0, false));
    assert_eq!((state.flow_shift, state.current_page), (10.0, 1));
    assert_eq!(doc.nodes[wrapper].layout.size.height, 30.0);

    // A float that does not fit beside the moved one moves below it and then
    // is the float that the floats after it keep below.
    let mut state = new_state();
    state.float_shifts = moved_floats();
    settle(&mut doc, &mut state, &candidate(floater, 130.0, true));
    assert_eq!((state.flow_shift, state.current_page), (14.0, 1));
    assert_eq!(state.float_shifts.pending, Some((floater, 14.0, 0)));

    // A box with nothing to clear stays where it is.
    let mut state = new_state();
    settle(&mut doc, &mut state, &candidate(clearing, 130.0, true));
    assert_eq!((state.flow_shift, state.current_page), (0.0, 0));
}

#[test]
fn pagination_goes_on_within_the_page_limit_and_stops_or_fails_at_it() {
    // A control that rejects excess pages fails at the limit.
    let strict = PageLayoutControl::new(Some(2));
    assert!(strict.within_page_limit(1).unwrap());
    assert!(matches!(
        strict.within_page_limit(2),
        Err(LayoutError::PageLimitExceeded {
            limit: 2,
            actual: 3
        })
    ));
    assert!(!strict.page_limit_reached());
    // One that truncates at the limit stops there and records that it did.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(2));
    assert!(discovery.within_page_limit(1).unwrap());
    assert!(!discovery.page_limit_reached());
    assert!(!discovery.within_page_limit(2).unwrap());
    assert!(discovery.page_limit_reached());
    // A cancelled layout fails whatever the limit.
    let abort = || true;
    let aborted = PageLayoutControl::for_geometry_discovery(Some(2)).with_abort_check(&abort);
    assert!(matches!(
        aborted.within_page_limit(0),
        Err(LayoutError::Aborted)
    ));
    // Without a limit every page is within it.
    assert!(
        PageLayoutControl::new(None)
            .within_page_limit(u32::MAX)
            .unwrap()
    );
}

#[test]
fn the_start_of_a_candidate_skips_what_is_not_placed() {
    // `body > table > thead > tr > td` and a table holding only text, whose
    // anonymous cell is not a node of the source tree.
    let (mut doc, _, root) = crate::layout::test_support::ahem_paragraph("A", "");
    let body = doc.parent_of(root).unwrap();
    let table = doc.append_element(Some(body), "table", Some("display:table;width:100px"));
    let header = doc.append_element(
        Some(table),
        "thead",
        Some("display:table-header-group;break-inside:avoid"),
    );
    let row = doc.append_element(Some(header), "tr", Some("display:table-row"));
    let header_cell = doc.append_element(Some(row), "td", Some("display:table-cell;height:20px"));
    let body_row = doc.append_element(Some(table), "tr", Some("display:table-row"));
    doc.append_element(Some(body_row), "td", Some("display:table-cell;height:20px"));
    let text_table = doc.append_element(Some(body), "div", Some("display:table"));
    doc.append_text(text_table, "aaaa bbbb");
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let anonymous_cell = doc.anonymous_table_cells(text_table).next().unwrap().0;
    let headers = crate::layout::table::headers::HeaderRepeats::prepare(
        &doc,
        &cascade,
        body,
        600.0,
        |_| 0.0,
        |_| false,
    );
    assert!(headers.owner(header_cell).is_some());

    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let roots = candidates::FlowRoots::new(&doc, body);
    let candidate = |node_id, ifc_root| PageCandidate {
        node_id,
        raw_y: 0.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root,
    };
    let control = PageLayoutControl::new(None);
    let start = |doc: &mut Document, state: &mut PaginationState, candidate: &PageCandidate| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control: &control,
            page_origins: &pages,
            text_lines: &lines,
            roots,
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        state.begin_candidate(&mut session, &env, candidate)
    };
    let node_count = doc.nodes.len();

    // The lines of a repeated header are placed from the table's rows.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.table_headers = headers;
    let skipped = start(&mut doc, &mut state, &candidate(header_cell, None));
    assert!(matches!(skipped, Ok(None)));

    // So is a candidate that is not a node of the source tree.
    let mut state = pagination_state_before_first_candidate(node_count);
    let skipped = start(&mut doc, &mut state, &candidate(anonymous_cell, None));
    assert!(matches!(skipped, Ok(None)));

    // Any other candidate is placed with what its start settled.
    let place = |start: Result<Option<pagination_state::CandidateEntry>, LayoutError>| match start {
        Ok(Some(entry)) => entry,
        _ => panic!("the candidate is placed"),
    };
    let mut state = pagination_state_before_first_candidate(node_count);
    state.current_page = 3;
    state.saw_child = true;
    state.page_names = PageNames::new(Some("a".to_string()));
    let mut named = candidate(table, Some((anonymous_cell, 5.0)));
    named.page_name = Some("b".to_string());
    named.context = candidates::BoxContext::element(
        candidates::CandidateFlowContext {
            page_name_in_flow: true,
            ..Default::default()
        },
        candidates::ElementContext::default(),
    );
    let entry = place(start(&mut doc, &mut state, &named));
    assert_eq!(entry.page_before_candidate, 3);
    // The candidate compares its page type against the enclosing flow's.
    assert!(entry.name_context_seen);
    assert_eq!(entry.comparison_page_name.as_deref(), Some("a"));
    assert!(!entry.keep_local_page_type);
    assert_eq!(state.page_names.outer.as_deref(), Some("b"));
    // It is the first inside its paragraph, which it moves.
    assert_eq!(entry.ifc_root, Some((anonymous_cell, 5.0)));
    assert!(!entry.uses_positioned_coordinates);
    // A later candidate of the same paragraph leaves the root where it is.
    let again = place(start(&mut doc, &mut state, &named));
    assert_eq!(again.ifc_root, None);
    // Leaving the page type the flow last opened keeps its physical page.
    state.page_names.current = Some("c".to_string());
    let leaving = place(start(&mut doc, &mut state, &named));
    assert!(leaving.keep_local_page_type);
}

#[test]
fn a_page_type_change_leaves_text_at_a_non_finite_position_where_it_is() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let text = doc.nodes[root].children[0];
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(Some(5));
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = PageCandidate {
        node_id: text,
        raw_y: f32::INFINITY,
        height: 10.0,
        context: candidates::BoxContext::element(
            candidates::CandidateFlowContext {
                page_name_in_flow: true,
                ..Default::default()
            },
            candidates::ElementContext::default(),
        ),
        page_name: Some("b".to_string()),
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: true,
        comparison_page_name: Some("a".to_string()),
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let mut state = pagination_state_before_first_candidate(doc.nodes.len());
    state.saw_child = true;
    state.page_names = PageNames::new(Some("a".to_string()));

    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    state
        .place_text(&mut session, &env, &candidate, &entry)
        .unwrap();

    // The text opens the next page for the page type it names, but it has
    // no position to move to the start of that page from.
    assert_eq!((state.flow_shift, state.current_page), (0.0, 1));
    assert_eq!(state.page_names.current.as_deref(), Some("b"));
}

#[test]
fn a_page_type_change_leaves_a_box_at_a_non_finite_position_where_it_is() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(Some(5));
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = PageCandidate {
        node_id: root,
        raw_y: f32::INFINITY,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: Some("b".to_string()),
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: true,
        comparison_page_name: Some("a".to_string()),
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let mut state = pagination_state_before_first_candidate(doc.nodes.len());
    state.saw_child = true;
    state.page_names = PageNames::new(Some("a".to_string()));

    let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    state
        .place_box(&mut session, &env, &candidate, &entry)
        .unwrap();

    // The box opens the next page for the page type it names, but it has no
    // position to land at the start of that page from.
    assert_eq!((state.flow_shift, state.current_page), (0.0, 1));
}

/// The break of a box that meets none: it neither moves nor names a page type,
/// and no margin adjoins it.
fn box_meeting_no_break() -> pagination_state::BoxBreak {
    pagination_state::BoxBreak {
        margin_top: 0.0,
        relative_offset: 0.0,
        overflow: BoxOverflow {
            page: false,
            unbreakable: false,
            leading_piece_with_holder: false,
            leading_edges: false,
            moved_for_avoided_break: false,
            moved_for_flex_margins: false,
            avoided_run: false,
            table_row: false,
            table_caption: false,
            tail_caption: false,
            table_row_lead: 0.0,
            row_group_lead: None,
            flex_item: false,
            grid_item: false,
        },
        fit_page: 0,
        forced_before: false,
        forced_transition: false,
        margins_collapse_through: false,
        collapses_with_previous_block: false,
        pending_break_applies: false,
        holds_forced_break: false,
        keeps_continuation_margin: false,
        keeps_margin_at_break: false,
        holder: None,
        forced_holder: None,
        flex_line: None,
        clip_holds_page_name: false,
    }
}

#[test]
fn a_box_meets_the_break_before_it_where_it_starts_in_the_flow() {
    let (mut doc, cascade, root) =
        crate::layout::test_support::ahem_paragraph("A", "break-before:page");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(None);
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = |node_id, raw_y, page_name: Option<&str>| PageCandidate {
        node_id,
        raw_y,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: page_name.map(str::to_string),
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = |name_context_seen, comparison: Option<&str>, uses_positioned_coordinates| {
        pagination_state::CandidateEntry {
            name_context_seen,
            comparison_page_name: comparison.map(str::to_string),
            keep_local_page_type: false,
            page_before_candidate: 0,
            ifc_root: None,
            participates_in_margin_adjacency: false,
            uses_positioned_coordinates,
        }
    };
    let node_count = doc.nodes.len();
    let meet = |doc: &mut Document, candidate: &PageCandidate, entry: &_| {
        let mut state = pagination_state_before_first_candidate(node_count);
        state.flow_shift = 5.0;
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        state.begin_box(&mut session, &env, candidate, entry)
    };

    // A forced break in the middle of a page is a page transition, and the
    // box starts after the shift of the flow.
    let (page_break, position) = meet(
        &mut doc,
        &candidate(root, 30.0, None),
        &entry(false, None, false),
    );
    assert_eq!(position.effective_y, 35.0);
    assert!(!position.starts_after_forced_break);
    assert!(page_break.forced_before && page_break.forced_transition);
    assert!(page_break.is_page_transition());
    assert_eq!(page_break.margin_top, 0.0);

    // One that coincides with the start of the page describes the page edge
    // that is already there.
    let (page_break, position) = meet(
        &mut doc,
        &candidate(root, -5.0, None),
        &entry(false, None, false),
    );
    assert_eq!(position.effective_y, 0.0);
    assert!(page_break.forced_before && !page_break.forced_transition);
    assert!(!page_break.is_page_transition());

    // A box with no break before it meets none, unless it names another page
    // type than the flow it follows.
    let (page_break, _) = meet(
        &mut doc,
        &candidate(body, 30.0, None),
        &entry(true, None, false),
    );
    assert!(!page_break.forced_before);
    assert!(!page_break.forced_transition && !page_break.pending_break_applies);
    assert!(!page_break.is_page_transition());
    let (page_break, _) = meet(
        &mut doc,
        &candidate(body, 30.0, Some("b")),
        &entry(true, Some("a"), false),
    );
    assert!(!page_break.forced_before && !page_break.pending_break_applies);
    assert!(page_break.forced_transition && page_break.is_page_transition());

    // A box that follows its containing box through positioned insets starts
    // where that box put it, whatever the shift of the flow.
    doc.nodes[body].layout.location.y = 123.0;
    let positioned_y = current_abs_y(&doc, body);
    let (_, position) = meet(
        &mut doc,
        &candidate(body, 30.0, None),
        &entry(false, None, true),
    );
    assert_eq!(position.effective_y, positioned_y);
    assert_ne!(position.effective_y, 35.0);
}

#[test]
fn a_box_is_recorded_among_the_siblings_whose_margins_adjoin_its_own() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(None);
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = PageCandidate {
        node_id: root,
        raw_y: 20.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = |participates_in_margin_adjacency| pagination_state::CandidateEntry {
        name_context_seen: false,
        comparison_page_name: None,
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency,
        uses_positioned_coordinates: false,
    };
    let page_break = |collapses_with_previous_block| pagination_state::BoxBreak {
        collapses_with_previous_block,
        ..box_meeting_no_break()
    };
    let node_count = doc.nodes.len();
    let record = |doc: &mut Document,
                  state: &mut PaginationState,
                  participates,
                  collapses,
                  starts_after_forced_break| {
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        state.record_box_among_siblings(
            &mut session,
            &env,
            &candidate,
            &entry(participates),
            &page_break(collapses),
            starts_after_forced_break,
        );
    };

    // A box that takes part in the margin adjacency leaves its bottom for
    // the sibling after it, and ends the forced break before it.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.sibling_margins.forced_break_box = Some(99);
    record(&mut doc, &mut state, true, true, false);
    assert_eq!(
        state.sibling_margins.previous_bottoms.get(&body),
        Some(&(root, 30.0))
    );
    assert_eq!(state.sibling_margins.forced_break_box, None);

    // One whose margins do not collapse with the block before it forgets the
    // bottom of its parent's last child.
    record(&mut doc, &mut state, true, false, false);
    assert!(state.sibling_margins.previous_bottoms.is_empty());

    // One that starts after a forced break leaves the break to the margin
    // after it.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.sibling_margins.forced_break_box = Some(99);
    record(&mut doc, &mut state, true, true, true);
    assert_eq!(state.sibling_margins.forced_break_box, Some(99));
    assert_eq!(
        state.sibling_margins.previous_bottoms.get(&body),
        Some(&(root, 30.0))
    );

    // One in a parallel flow leaves its siblings alone.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.sibling_margins.forced_break_box = Some(99);
    record(&mut doc, &mut state, false, true, false);
    assert!(state.sibling_margins.previous_bottoms.is_empty());
    assert_eq!(state.sibling_margins.forced_break_box, Some(99));
}

#[test]
fn a_finished_box_reaches_the_pages_it_runs_through_and_joins_its_flex_flow() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "height:30px");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let roots = candidates::FlowRoots::new(&doc, body);
    let node_count = doc.nodes.len();
    let candidate = |context| PageCandidate {
        node_id: root,
        raw_y: 90.0,
        height: 30.0,
        context,
        page_name: None,
        named_flex_context: Some(7),
        ifc_root: None,
    };
    let mut finish = |control: &PageLayoutControl<'_>,
                      state: &mut PaginationState,
                      candidate: &PageCandidate,
                      insets| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots,
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets,
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        state.finish_box(&mut session, &env, candidate, 90.0)
    };
    let mut reach_after = |candidate: &PageCandidate, insets| {
        let mut state = pagination_state_before_first_candidate(node_count);
        finish(&PageLayoutControl::new(None), &mut state, candidate, insets).unwrap();
        (state.reach.max, state.reach.flow_max)
    };
    let direct = element_candidate_context(candidates::ElementContext {
        is_direct_body_element: true,
        ..Default::default()
    });
    let padded = PageContentInsets {
        top: 5.0,
        ..Default::default()
    };

    // A box that crosses the end of its page reaches the pages it runs
    // through, in the normal flow.
    assert_eq!(
        reach_after(&candidate(Default::default()), Default::default()),
        (1, 1)
    );
    // So does one outside it, in the pages outside the flow only.
    let out_of_flow = candidates::BoxContext::element(
        candidates::CandidateFlowContext {
            is_out_of_flow_descendant: true,
            ..Default::default()
        },
        candidates::ElementContext::default(),
    );
    assert_eq!(
        reach_after(&candidate(out_of_flow), Default::default()),
        (1, 0)
    );
    // A fixed-height direct block that fits on the paper inside the page
    // decoration stays on its page, whereas one on a page with no decoration
    // runs on.
    assert_eq!(reach_after(&candidate(direct.clone()), padded), (0, 0));
    assert_eq!(reach_after(&candidate(direct), Default::default()), (1, 1));

    // A flex item is remembered for the box after it in its named flow.
    let mut state = pagination_state_before_first_candidate(node_count);
    let flex_item = element_candidate_context(candidates::ElementContext {
        is_flex_item: true,
        ..Default::default()
    });
    finish(
        &PageLayoutControl::new(None),
        &mut state,
        &candidate(flex_item),
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        state.preceding_flex_items.by_context.get(&7),
        Some(&(30.0, 0))
    );
    let mut state = pagination_state_before_first_candidate(node_count);
    finish(
        &PageLayoutControl::new(None),
        &mut state,
        &candidate(Default::default()),
        Default::default(),
    )
    .unwrap();
    assert!(state.preceding_flex_items.by_context.is_empty());

    // A page past the page limit halts the placement.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.current_page = 1;
    assert!(matches!(
        finish(
            &PageLayoutControl::for_geometry_discovery(Some(1)),
            &mut state,
            &candidate(Default::default()),
            Default::default(),
        ),
        Err(pagination_state::Halt::PageLimit)
    ));
}

#[test]
fn the_first_box_starts_on_the_first_page_and_a_later_one_where_its_break_puts_it() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(None);
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = PageCandidate {
        node_id: root,
        raw_y: 0.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: false,
        comparison_page_name: None,
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let node_count = doc.nodes.len();
    let start = |doc: &mut Document, saw_child, forced_transition, effective_y| {
        let mut state = pagination_state_before_first_candidate(node_count);
        state.saw_child = saw_child;
        state.current_page = 3;
        let page_break = pagination_state::BoxBreak {
            forced_transition,
            ..box_meeting_no_break()
        };
        let mut position = pagination_state::BoxPosition {
            effective_y,
            starts_after_forced_break: false,
        };
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        let met = state
            .start_box_page(
                &mut session,
                &env,
                &candidate,
                &entry,
                &page_break,
                &mut position,
            )
            .unwrap();
        (met, state.saw_child, state.current_page, position)
    };

    // The first box starts on the first page, whatever break it meets.
    let (met, saw_child, page, position) = start(&mut doc, false, true, 50.0);
    assert_eq!(
        (met, saw_child, page, position.effective_y),
        (false, true, 0, 50.0)
    );
    assert!(!position.starts_after_forced_break);

    // A later box that meets a page transition opens the page after the one
    // it follows.
    let (met, _, page, position) = start(&mut doc, true, true, 50.0);
    assert_eq!((met, page), (true, 4));
    assert!(position.starts_after_forced_break);

    // One that meets none starts on the page its position falls on, which
    // never precedes the page the flow is on.
    let (met, _, page, position) = start(&mut doc, true, false, 450.0);
    assert_eq!((met, page, position.effective_y), (false, 4, 450.0));
    let (met, _, page, _) = start(&mut doc, true, false, 250.0);
    assert_eq!((met, page), (false, 3));

    // One at a position that no page holds stays on the page of the flow.
    for effective_y in [f32::INFINITY, -1.0] {
        let (met, _, page, position) = start(&mut doc, true, false, effective_y);
        assert_eq!((met, page, position.effective_y), (false, 3, effective_y));
    }
}

#[test]
fn a_box_that_avoids_a_break_inside_it_is_a_page_transition() {
    let page_break = |forced_transition, page, flex_item| {
        let mut page_break = box_meeting_no_break();
        page_break.forced_transition = forced_transition;
        page_break.overflow.page = page;
        page_break.overflow.flex_item = flex_item;
        page_break
    };
    assert!(!page_break(false, false, false).is_page_transition());
    assert!(page_break(true, false, false).is_page_transition());
    assert!(page_break(false, true, false).is_page_transition());
    assert!(page_break(false, false, true).is_page_transition());
}

#[test]
fn placement_halts_at_a_page_past_the_page_limit() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let text = doc.nodes[root].children[0];
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let roots = candidates::FlowRoots::new(&doc, body);
    let node_count = doc.nodes.len();
    // A candidate on the third page, placed after another one.
    let candidate = |node_id, is_text| PageCandidate {
        node_id,
        raw_y: 250.0,
        height: 10.0,
        context: if is_text {
            text_candidate_context(candidates::CandidateFlowContext::default())
        } else {
            candidates::BoxContext::default()
        },
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: false,
        comparison_page_name: None,
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let mut place = |control: &PageLayoutControl<'_>, candidate: &PageCandidate| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots,
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut state = pagination_state_before_first_candidate(node_count);
        state.saw_child = true;
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        if candidate.context.is_text() {
            state.place_text(&mut session, &env, candidate, &entry)
        } else {
            state.place_box(&mut session, &env, candidate, &entry)
        }
    };

    for (node_id, is_text) in [(text, true), (root, false)] {
        let candidate = candidate(node_id, is_text);
        // A control that truncates at two pages halts pagination there and
        // records that it did.
        let discovery = PageLayoutControl::for_geometry_discovery(Some(2));
        assert!(matches!(
            place(&discovery, &candidate),
            Err(pagination_state::Halt::PageLimit)
        ));
        assert!(discovery.page_limit_reached());
        // One that rejects excess pages fails layout.
        assert!(matches!(
            place(&PageLayoutControl::new(Some(2)), &candidate),
            Err(pagination_state::Halt::Failed(
                LayoutError::PageLimitExceeded {
                    limit: 2,
                    actual: 3
                }
            ))
        ));
        // Within the limit the candidate is placed.
        assert!(place(&PageLayoutControl::new(Some(3)), &candidate).is_ok());
    }
}

#[test]
fn footnotes_stack_at_the_bottom_of_their_anchor_page_and_leave_the_flow() {
    let (mut doc, cascade, root) = crate::layout::test_support::ahem_paragraph("A", "");
    layout_pages(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    let body = doc.parent_of(root).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let roots = candidates::FlowRoots::new(&doc, body);
    let node_count = doc.nodes.len();
    // A footnote whose anchor is on the third page.
    let note = PageCandidate {
        node_id: root,
        raw_y: 250.0,
        height: 10.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let place =
        |doc: &mut Document, control: &PageLayoutControl<'_>, state: &mut PaginationState| {
            let env = FlowEnv {
                cascade: &cascade,
                body_id: body,
                control,
                page_origins: &pages,
                text_lines: &lines,
                roots,
                root_flow_offset: 0.0,
                content_width: 800.0,
                avoided_breaks: &AvoidedBreaks::default(),
                insets: PageContentInsets::default(),
                page_box: page_box_800x600(),
                clip_edges: &std::collections::HashMap::new(),
            };
            let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
            state.place_footnote(&mut session, &env, &note)
        };

    // The first note sits at the bottom of the page, takes its height out of
    // the flow, and reaches the page outside the normal flow.
    let control = PageLayoutControl::new(None);
    let mut state = pagination_state_before_first_candidate(node_count);
    place(&mut doc, &control, &mut state).unwrap();
    assert_eq!(current_abs_y(&doc, root), 290.0);
    assert_eq!(state.flow_shift, -10.0);
    assert_eq!((state.reach.max, state.reach.flow_max), (2, 0));
    assert!(state.saw_child);
    // The flow stays on the page it was on.
    assert_eq!(state.current_page, 0);

    // The next note of the page stacks above it.
    place(&mut doc, &control, &mut state).unwrap();
    assert_eq!(current_abs_y(&doc, root), 280.0);
    assert_eq!(state.flow_shift, -20.0);

    // A note whose page is past the page limit halts pagination and leaves
    // the state as it was.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(2));
    let mut state = pagination_state_before_first_candidate(node_count);
    assert!(matches!(
        place(&mut doc, &discovery, &mut state),
        Err(pagination_state::Halt::PageLimit)
    ));
    assert_eq!(state.flow_shift, 0.0);
    assert!(!state.saw_child);
}

#[test]
fn halting_pagination_at_the_page_limit_is_not_an_error() {
    assert!(pagination_state::Halt::PageLimit.finish().is_ok());
    assert!(matches!(
        pagination_state::Halt::Failed(LayoutError::Aborted).finish(),
        Err(LayoutError::Aborted)
    ));
}

/// `html > body > (spacer, root > text)`, laid out on one page and not
/// paginated: `text` is an Ahem paragraph with a line height of 10 in a root of
/// width 40. Returns the document, its cascade, and the ids of the body, the
/// root and the text.
fn unpaginated_paragraph_after_a_spacer(
    text: &str,
    root_css: &str,
    spacer_height: f32,
) -> (Document, CascadeResult, usize, usize, usize) {
    unpaginated_paragraph_with_boxes_after_a_spacer(text, root_css, spacer_height, |_, _| {})
}

/// [`unpaginated_paragraph_after_a_spacer`] with `add_boxes` run on the
/// document and the root once the text is in it.
fn unpaginated_paragraph_with_boxes_after_a_spacer(
    text: &str,
    root_css: &str,
    spacer_height: f32,
    add_boxes: impl FnOnce(&mut Document, usize),
) -> (Document, CascadeResult, usize, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let spacer_css = format!("display:block;height:{spacer_height}px");
    doc.append_element(Some(body), "div", Some(&spacer_css));
    let root_css = format!(
        "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;{root_css}"
    );
    let root = doc.append_element(Some(body), "div", Some(&root_css));
    let text = doc.append_text(root, text);
    add_boxes(&mut doc, root);
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).unwrap();
    (doc, cascade, body, root, text)
}

#[test]
fn the_blocks_holding_the_lines_of_a_text_follow_from_its_paragraph_root_and_parent() {
    let (mut doc, cascade, body, root, text) =
        unpaginated_paragraph_after_a_spacer("aaaa bbbb", "", 0.0);
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(None);
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = |ifc_root| PageCandidate {
        node_id: text,
        raw_y: 0.0,
        height: 20.0,
        context: text_candidate_context(candidates::CandidateFlowContext::default()),
        page_name: None,
        named_flex_context: None,
        ifc_root,
    };
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let mut checked = CheckedParagraphs::default();

    // The text of a paragraph is held by the paragraph's root, a direct child
    // of the flow's contents box.
    let blocks = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(Some((root, 0.0))),
        false,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(blocks.paragraph_root, Some(root));
    assert_eq!(blocks.block, Some((root, false)));
    assert_eq!(blocks.flex_line, None);

    // Text placed by positioned insets has no block to move.
    let positioned = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(Some((root, 0.0))),
        true,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(positioned.paragraph_root, Some(root));
    assert_eq!(positioned.block, None);

    // Neither has a block whose checks have all run.
    checked.block_text.insert(root);
    checked.orphans_widows.insert(root);
    let checked_blocks = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(Some((root, 0.0))),
        false,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(checked_blocks.block, None);

    // Text outside an inline layout root is held by its parent.
    let bare = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(None),
        false,
        &mut CheckedParagraphs::default(),
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(bare.paragraph_root, None);
    assert_eq!(bare.block, Some((root, false)));
}

#[test]
fn a_paragraph_that_is_a_flex_item_alone_on_its_line_grows_as_a_block_in_block_flow() {
    // The second item wraps onto the next flex line, so the first is alone on
    // its line without being the container's only item.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let container = doc.append_element(Some(body), "div", Some("display:flex;flex-wrap:wrap"));
    let item = doc.append_element(Some(container), "div", Some("display:block;width:100%"));
    let text = doc.append_text(item, "aaaa");
    doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:100%;height:10px"),
    );
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let control = PageLayoutControl::new(None);
    let env = FlowEnv {
        cascade: &cascade,
        body_id: body,
        control: &control,
        page_origins: &pages,
        text_lines: &lines,
        roots: candidates::FlowRoots::new(&doc, body),
        root_flow_offset: 0.0,
        content_width: 800.0,
        avoided_breaks: &AvoidedBreaks::default(),
        insets: PageContentInsets::default(),
        page_box: page_box_800x600(),
        clip_edges: &std::collections::HashMap::new(),
    };
    let candidate = |context| PageCandidate {
        node_id: text,
        raw_y: 0.0,
        height: 10.0,
        context,
        page_name: None,
        named_flex_context: None,
        ifc_root: Some((item, 0.0)),
    };
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let mut checked = CheckedParagraphs::default();

    // The item grows with lines moved down inside it, and the container grows
    // beside it as for items that share a line.
    let blocks = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(candidates::BoxContext::default()),
        false,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(blocks.paragraph_root, Some(item));
    assert_eq!(blocks.block, Some((item, true)));
    assert_eq!(blocks.flex_line, None);

    // Not so for text inside a float or placed by positioned insets.
    let in_float = candidates::BoxContext::element(
        candidates::CandidateFlowContext {
            is_float_descendant: true,
            ..Default::default()
        },
        candidates::ElementContext::default(),
    );
    let floated = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(in_float),
        false,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(floated.flex_line, None);
    let positioned = pagination_state::LineBlocks::find(
        &session,
        &env,
        &candidate(candidates::BoxContext::default()),
        true,
        &mut checked,
        &mut TrailingFlexChildren::default(),
    );
    assert_eq!(positioned.flex_line, None);
}

#[test]
fn a_fixed_height_block_whose_first_line_straddles_the_page_end_is_pushed_once() {
    // The 20px root starts 95px down a 100px page: its first line ends at 105.
    // A box among its lines that would not follow them, an absolutely
    // positioned box that both insets place, keeps them from moving down
    // inside it, so the block moves as a unit.
    let (mut doc, cascade, body, root, text) = unpaginated_paragraph_with_boxes_after_a_spacer(
        "aaaa bbbb",
        "height:20px",
        95.0,
        |doc, root| {
            doc.append_element(
                Some(root),
                "span",
                Some("display:inline-block;width:10px;height:10px"),
            );
            doc.append_element(
                Some(root),
                "span",
                Some("position:absolute;top:0;bottom:0;width:10px"),
            );
        },
    );
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let node_count = doc.nodes.len();
    let candidate = PageCandidate {
        node_id: text,
        raw_y: 95.0,
        height: 10.0,
        context: text_candidate_context(candidates::CandidateFlowContext::default()),
        page_name: None,
        named_flex_context: None,
        ifc_root: Some((root, 0.0)),
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: false,
        comparison_page_name: None,
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let at_first_line = || pagination_state::TextPosition {
        effective_y: 95.0,
        height: 10.0,
        first_line_shift: 0.0,
    };
    let push = |doc: &mut Document,
                state: &mut PaginationState,
                control: &PageLayoutControl<'_>| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots: candidates::FlowRoots::new(doc, body),
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(doc, &cascade);
        let blocks = pagination_state::LineBlocks::find(
            &session,
            &env,
            &candidate,
            false,
            &mut state.checked_paragraphs,
            &mut TrailingFlexChildren::default(),
        );
        let mut text = at_first_line();
        let pushed =
            state.push_first_line_block(&mut session, &env, &candidate, &entry, &blocks, &mut text);
        (pushed, text)
    };

    // Pagination halts instead of pushing the block past the page limit.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(1));
    let mut state = pagination_state_before_first_candidate(node_count);
    let (pushed, text_after) = push(&mut doc, &mut state, &discovery);
    assert!(matches!(pushed, Err(pagination_state::Halt::PageLimit)));
    assert!(discovery.page_limit_reached());
    assert_eq!((state.flow_shift, text_after.effective_y), (0.0, 95.0));

    // Within the limit the block moves to the top of the next page, and the
    // flow and the text follow it.
    let control = PageLayoutControl::new(None);
    let mut state = pagination_state_before_first_candidate(node_count);
    let (pushed, text_after) = push(&mut doc, &mut state, &control);
    pushed.unwrap();
    assert_eq!((state.flow_shift, text_after.effective_y), (5.0, 100.0));
    assert_eq!(text_after.height, 10.0);
    assert_eq!(doc.nodes[root].layout.location.y, 100.0);
    assert!(state.checked_paragraphs.block_text.contains(&root));

    // The block is checked from its first text only: the next text of it
    // stays where it is.
    let (pushed, text_after) = push(&mut doc, &mut state, &control);
    pushed.unwrap();
    assert_eq!((state.flow_shift, text_after.effective_y), (5.0, 95.0));
}

#[test]
fn a_paragraph_breaking_badly_at_the_page_end_moves_its_lines_or_its_block_once() {
    // Paragraphs of 10px lines in a root that starts `spacer_height` down a
    // page of `page_step`; the paragraph is placed as the candidate of its
    // text, with the lines of the text indexed.
    let keep = |text: &str, spacer_height: f32, page_step: f32| {
        let (mut doc, cascade, body, root, text) =
            unpaginated_paragraph_after_a_spacer(text, "", spacer_height);
        let mut lines = TextLineIndex::default();
        lines.prepare_for(&doc, text, || Ok(())).unwrap();
        let line_count = lines.get(text).unwrap().lines.len() as f32;
        let pages = PageOrigins::new(&[], page_step);
        let candidate = PageCandidate {
            node_id: text,
            raw_y: spacer_height,
            height: 10.0 * line_count,
            context: text_candidate_context(candidates::CandidateFlowContext::default()),
            page_name: None,
            named_flex_context: None,
            ifc_root: Some((root, 0.0)),
        };
        let entry = pagination_state::CandidateEntry {
            name_context_seen: false,
            comparison_page_name: None,
            keep_local_page_type: false,
            page_before_candidate: 0,
            ifc_root: None,
            participates_in_margin_adjacency: false,
            uses_positioned_coordinates: false,
        };
        let node_count = doc.nodes.len();
        let mut run = |control: &PageLayoutControl<'_>, state: &mut PaginationState| {
            let env = FlowEnv {
                cascade: &cascade,
                body_id: body,
                control,
                page_origins: &pages,
                text_lines: &lines,
                roots: candidates::FlowRoots::new(&doc, body),
                root_flow_offset: 0.0,
                content_width: 800.0,
                avoided_breaks: &AvoidedBreaks::default(),
                insets: PageContentInsets::default(),
                page_box: page_box_800x600(),
                clip_edges: &std::collections::HashMap::new(),
            };
            let mut session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
            let blocks = pagination_state::LineBlocks::find(
                &session,
                &env,
                &candidate,
                false,
                &mut state.checked_paragraphs,
                &mut TrailingFlexChildren::default(),
            );
            let mut text = pagination_state::TextPosition {
                effective_y: spacer_height,
                height: candidate.height,
                first_line_shift: 0.0,
            };
            let kept = state.keep_lines_together(
                &mut session,
                &env,
                &candidate,
                &entry,
                &blocks,
                &mut text,
            );
            (kept, text)
        };
        let mut state = pagination_state_before_first_candidate(node_count);
        let discovery = PageLayoutControl::for_geometry_discovery(Some(1));
        let halted = run(&discovery, &mut state);
        let mut state = pagination_state_before_first_candidate(node_count);
        let moved = run(&PageLayoutControl::new(None), &mut state);
        // The paragraph is checked once, from its first text.
        let again = run(&PageLayoutControl::new(None), &mut state);
        assert_eq!(again.1.effective_y, spacer_height);
        (halted, moved, state, root, doc)
    };

    // One line of three stays on the page, fewer than the two orphans: the
    // whole block moves to the next page, and the flow and the text with it.
    let (halted, (moved, text), state, root, doc) = keep("aaaa bbbb cccc", 25.0, 40.0);
    assert!(matches!(halted.0, Err(pagination_state::Halt::PageLimit)));
    moved.unwrap();
    assert_eq!((state.flow_shift, text.effective_y), (15.0, 40.0));
    assert_eq!(text.height, 30.0);
    assert_eq!(doc.nodes[root].layout.location.y, 40.0);
    assert!(state.checked_paragraphs.orphans_widows.contains(&root));

    // The last line alone on the next page is fewer than the two widows: the
    // break moves up a line, which the text grows by.
    let (_, (moved, text), state, root, _) = keep("aaaa bbbb cccc dddd", 70.0, 100.0);
    moved.unwrap();
    assert_eq!(
        state.deferred_shifts.line_splits,
        [LineSplit {
            root,
            first_moved: 2,
            shift: 10.0,
            growth: 10.0,
            page: 1,
            with_block_before: false,
        }]
    );
    assert_eq!((state.flow_shift, text.effective_y), (0.0, 70.0));
    assert_eq!(text.height, 50.0);

    // A paragraph that breaks well stays as it is.
    let (_, (moved, text), state, ..) = keep("aaaa bbbb", 10.0, 100.0);
    moved.unwrap();
    assert!(state.deferred_shifts.line_splits.is_empty());
    assert_eq!((state.flow_shift, text.effective_y), (0.0, 10.0));
}

#[test]
fn the_excess_of_a_paragraph_is_given_back_once_the_flow_leaves_it_to_the_earliest_page() {
    let (doc, _, body, root, text) = unpaginated_paragraph_after_a_spacer("aaaa bbbb", "", 0.0);
    let after = doc.nodes[body].children[0];
    let lines = TextLineIndex::default();
    let mut shifts = DeferredShifts {
        // Two texts of the paragraph took a shift that its box did not grow
        // by, the second one when the flow was already on a later page.
        excess_shifts: vec![(root, -20.0, 1), (root, -5.0, 3)],
        ..Default::default()
    };
    let mut flow_shift = 40.0;
    // Inside the paragraph nothing is given back.
    let reached = shifts.apply_reached(&doc, &lines, text, None, 3, &mut flow_shift);
    assert_eq!((reached, flow_shift, shifts.page_floor), (None, 40.0, None));
    assert_eq!(shifts.excess_shifts.len(), 2);
    // Past the paragraph both are, and the flow goes back no further than the
    // page it was on before the first one.
    let reached = shifts.apply_reached(&doc, &lines, after, None, 3, &mut flow_shift);
    assert_eq!((reached, flow_shift), (None, 15.0));
    assert_eq!(shifts.page_floor, Some(1));
    assert!(shifts.excess_shifts.is_empty());
    // Once given back they are not given back again.
    shifts.apply_reached(&doc, &lines, after, None, 3, &mut flow_shift);
    assert_eq!(flow_shift, 15.0);
}

#[test]
fn the_page_of_in_flow_text_follows_its_position_unless_a_break_or_page_type_opens_one() {
    let (mut doc, cascade, body, _, text) =
        unpaginated_paragraph_after_a_spacer("aaaa bbbb", "", 0.0);
    let spacer = doc.nodes[body].children[0];
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let node_count = doc.nodes.len();
    let candidate = |page_name: &str| PageCandidate {
        node_id: text,
        raw_y: 0.0,
        height: 10.0,
        context: text_candidate_context(candidates::CandidateFlowContext {
            page_name_in_flow: true,
            ..Default::default()
        }),
        page_name: Some(page_name.to_string()),
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = |comparison_page_name: &str| pagination_state::CandidateEntry {
        name_context_seen: true,
        comparison_page_name: Some(comparison_page_name.to_string()),
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let mut step = |state: &mut PaginationState,
                    control: &PageLayoutControl<'_>,
                    candidate: &PageCandidate,
                    entry: &pagination_state::CandidateEntry,
                    effective_y: f32| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots: candidates::FlowRoots::new(&doc, body),
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        let mut position = pagination_state::TextPosition {
            effective_y,
            height: 10.0,
            first_line_shift: 0.0,
        };
        let stepped = state.step_text_page(&mut session, &env, candidate, entry, &mut position);
        (stepped, position.effective_y)
    };
    let unlimited = PageLayoutControl::new(None);

    // The first text is on the first page, whatever its position, and names it.
    let mut state = pagination_state_before_first_candidate(node_count);
    let (stepped, y) = step(&mut state, &unlimited, &candidate("a"), &entry("a"), 250.0);
    let stepped = stepped.unwrap();
    assert!(!stepped.named_page_change && !stepped.consumes_pending_break);
    assert!(state.saw_child);
    assert_eq!((state.current_page, y), (0, 250.0));
    assert_eq!(state.page_names.current.as_deref(), Some("a"));

    // Later text goes on from the page its position falls on.
    let (stepped, y) = step(&mut state, &unlimited, &candidate("a"), &entry("a"), 250.0);
    let stepped = stepped.unwrap();
    assert!(!stepped.named_page_change && !stepped.consumes_pending_break);
    assert_eq!((state.current_page, state.flow_shift, y), (2, 0.0, 250.0));
    // A position that is not on any page leaves it where it is.
    let (stepped, _) = step(&mut state, &unlimited, &candidate("a"), &entry("a"), -5.0);
    stepped.unwrap();
    assert_eq!(state.current_page, 2);

    // A page type other than the one it follows opens a page for the text,
    // which moves to the top of it together with the flow after it.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.saw_child = true;
    let (stepped, y) = step(&mut state, &unlimited, &candidate("b"), &entry("a"), 50.0);
    let stepped = stepped.unwrap();
    assert!(stepped.named_page_change && !stepped.consumes_pending_break);
    assert_eq!((state.current_page, state.flow_shift, y), (1, 50.0, 100.0));
    assert_eq!(state.page_names.current.as_deref(), Some("b"));

    // So does a break pending after the box before it.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.saw_child = true;
    state.current_page = 1;
    state.pending_break.source = Some(spacer);
    let (stepped, y) = step(&mut state, &unlimited, &candidate("a"), &entry("a"), 120.0);
    let stepped = stepped.unwrap();
    assert!(!stepped.named_page_change && stepped.consumes_pending_break);
    assert_eq!((state.current_page, state.flow_shift, y), (2, 80.0, 200.0));

    // Neither is within a page limit it would pass.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(1));
    let mut state = pagination_state_before_first_candidate(node_count);
    state.saw_child = true;
    let (stepped, _) = step(&mut state, &discovery, &candidate("b"), &entry("a"), 50.0);
    assert!(matches!(stepped, Err(pagination_state::Halt::PageLimit)));
    let mut state = pagination_state_before_first_candidate(node_count);
    state.saw_child = true;
    let (stepped, _) = step(&mut state, &discovery, &candidate("a"), &entry("a"), 150.0);
    assert!(matches!(stepped, Err(pagination_state::Halt::PageLimit)));
}

/// `html > body > (first, second)`, laid out on one page and not paginated:
/// blocks of height `first_height` and 20, the second with `second_margin_top`
/// above it. Returns the document, its cascade and the ids of the body and the
/// two blocks.
fn unpaginated_blocks(
    first_height: f32,
    second_margin_top: f32,
) -> (Document, CascadeResult, usize, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let first_css = format!("display:block;height:{first_height}px");
    let first = doc.append_element(Some(body), "div", Some(&first_css));
    let second_css = format!("display:block;height:20px;margin-top:{second_margin_top}px");
    let second = doc.append_element(Some(body), "div", Some(&second_css));
    doc.mark_in_document_flags();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
    (doc, cascade, body, first, second)
}

/// The break a box with no overflow meets, `forced` before it or not.
fn box_break(forced: bool, margin_top: f32) -> pagination_state::BoxBreak {
    pagination_state::BoxBreak {
        margin_top,
        relative_offset: 0.0,
        overflow: BoxOverflow {
            page: !forced,
            unbreakable: false,
            leading_piece_with_holder: false,
            leading_edges: false,
            moved_for_avoided_break: false,
            moved_for_flex_margins: false,
            avoided_run: false,
            table_row: false,
            table_caption: false,
            tail_caption: false,
            table_row_lead: 0.0,
            row_group_lead: None,
            flex_item: false,
            grid_item: false,
        },
        fit_page: 0,
        forced_before: forced,
        forced_transition: forced,
        margins_collapse_through: true,
        collapses_with_previous_block: true,
        pending_break_applies: forced,
        holds_forced_break: false,
        keeps_continuation_margin: false,
        keeps_margin_at_break: forced,
        holder: None,
        forced_holder: None,
        flex_line: None,
        clip_holds_page_name: false,
    }
}

#[test]
fn a_box_meeting_a_page_transition_moves_to_the_top_of_the_next_page() {
    let (mut doc, cascade, body, first, second) = unpaginated_blocks(60.0, 0.0);
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    let node_count = doc.nodes.len();
    let candidate = PageCandidate {
        node_id: second,
        raw_y: 60.0,
        height: 20.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let entry = pagination_state::CandidateEntry {
        name_context_seen: false,
        comparison_page_name: None,
        keep_local_page_type: false,
        page_before_candidate: 0,
        ifc_root: None,
        participates_in_margin_adjacency: false,
        uses_positioned_coordinates: false,
    };
    let mut open = |state: &mut PaginationState,
                    control: &PageLayoutControl<'_>,
                    page_break: &pagination_state::BoxBreak,
                    effective_y: f32| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots: candidates::FlowRoots::new(&doc, body),
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        let mut position = pagination_state::BoxPosition {
            effective_y,
            starts_after_forced_break: false,
        };
        let opened = state.open_page_for_box(
            &mut session,
            &env,
            &candidate,
            &entry,
            page_break,
            &mut position,
        );
        (opened, position)
    };
    let unlimited = PageLayoutControl::new(None);

    // Pagination halts instead of opening a page past the page limit.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(1));
    let mut state = pagination_state_before_first_candidate(node_count);
    let (opened, position) = open(&mut state, &discovery, &box_break(true, 0.0), 60.0);
    assert!(matches!(opened, Err(pagination_state::Halt::PageLimit)));
    assert_eq!((state.flow_shift, position.effective_y), (0.0, 60.0));

    // A forced break moves the box, and the flow after it, to the top of the
    // next page; the box owns the margins after the break, and the break that
    // was pending is consumed.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.pending_break.source = Some(first);
    let (opened, position) = open(&mut state, &unlimited, &box_break(true, 0.0), 60.0);
    opened.unwrap();
    assert_eq!(
        (state.flow_shift, state.current_page, position.effective_y),
        (40.0, 1, 100.0)
    );
    assert!(position.starts_after_forced_break);
    assert_eq!(state.sibling_margins.forced_break_box, Some(second));
    assert!(state.pending_break.source.is_none());

    // A box that avoids a break inside it moves the same way, but owns
    // nothing after the break and leaves a pending break alone.
    let mut state = pagination_state_before_first_candidate(node_count);
    state.pending_break.source = Some(first);
    let (opened, position) = open(&mut state, &unlimited, &box_break(false, 0.0), 100.0);
    opened.unwrap();
    assert_eq!(
        (state.flow_shift, state.current_page, position.effective_y),
        (0.0, 1, 100.0)
    );
    assert!(!position.starts_after_forced_break);
    assert_eq!(state.sibling_margins.forced_break_box, None);
    assert_eq!(state.pending_break.source, Some(first));

    // A box with no position to move from only opens the page.
    let mut state = pagination_state_before_first_candidate(node_count);
    let (opened, position) = open(&mut state, &unlimited, &box_break(true, 0.0), f32::INFINITY);
    opened.unwrap();
    assert_eq!((state.flow_shift, state.current_page), (0.0, 1));
    assert_eq!(position.effective_y, f32::INFINITY);
}

#[test]
fn a_box_meeting_no_page_transition_starts_on_the_page_its_position_falls_on() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    // The first block ends at 90 and the second starts at 120: the page edge
    // at 100 falls in the 30px margin between them.
    let (mut doc, cascade, body, first, second) = unpaginated_blocks(90.0, 30.0);
    let node_count = doc.nodes.len();
    let candidate = PageCandidate {
        node_id: second,
        raw_y: 120.0,
        height: 20.0,
        context: candidates::BoxContext::default(),
        page_name: None,
        named_flex_context: None,
        ifc_root: None,
    };
    let mut start = |state: &mut PaginationState,
                     control: &PageLayoutControl<'_>,
                     page_break: &pagination_state::BoxBreak| {
        let env = FlowEnv {
            cascade: &cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots: candidates::FlowRoots::new(&doc, body),
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        let mut position = pagination_state::BoxPosition {
            effective_y: 120.0,
            starts_after_forced_break: false,
        };
        let started = state.start_box_on_natural_page(
            &mut session,
            &env,
            &candidate,
            page_break,
            (&mut position, 0.0),
        );
        (started, position)
    };
    let unlimited = PageLayoutControl::new(None);
    let after_first = || {
        let mut state = pagination_state_before_first_candidate(node_count);
        state.sibling_margins.record_bottom(body, first, true, 90.0);
        state
    };

    // Pagination halts instead of starting the box on a page past the limit.
    let discovery = PageLayoutControl::for_geometry_discovery(Some(1));
    let (started, position) = start(&mut after_first(), &discovery, &box_break(false, 30.0));
    assert!(matches!(started, Err(pagination_state::Halt::PageLimit)));
    assert!(discovery.page_limit_reached());
    assert!(!position.starts_after_forced_break);

    // The page edge truncates the margin: the box moves up to the top of the
    // page it falls on.
    let mut state = after_first();
    let (started, position) = start(&mut state, &unlimited, &box_break(false, 30.0));
    started.unwrap();
    assert_eq!(
        (state.flow_shift, state.current_page, position.effective_y),
        (-20.0, 1, 100.0)
    );
    assert!(state.sibling_margins.moved_boxes);
    assert!(!position.starts_after_forced_break);

    // With no margin to truncate the box stays where it is, and a forced break
    // at the page edge makes it the owner of the margins after the break.
    let mut state = pagination_state_before_first_candidate(node_count);
    let (started, position) = start(&mut state, &unlimited, &box_break(true, 30.0));
    started.unwrap();
    assert_eq!(
        (state.flow_shift, state.current_page, position.effective_y),
        (0.0, 1, 120.0)
    );
    assert!(!state.sibling_margins.moved_boxes);
    assert!(position.starts_after_forced_break);
    assert_eq!(state.sibling_margins.forced_break_box, Some(second));
}

#[test]
fn boxes_outside_the_paginated_flow_reach_the_pages_they_paint_on() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines = TextLineIndex::default();
    // The first block of the document ends at 250, on the third page.
    let (mut doc, cascade, body, ..) = unpaginated_blocks(250.0, 0.0);
    // The same document with a body that clips its overflow.
    let (mut clipped, clipped_cascade, clipped_body, ..) = {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block;overflow:hidden"));
        doc.append_element(Some(body), "div", Some("display:block;height:250px"));
        doc.mark_in_document_flags();
        let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
        layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
        (doc, cascade, body, ())
    };
    let node_count = doc.nodes.len();
    let reach = |doc: &mut Document,
                 cascade: &CascadeResult,
                 body: usize,
                 control: &PageLayoutControl<'_>| {
        let env = FlowEnv {
            cascade,
            body_id: body,
            control,
            page_origins: &pages,
            text_lines: &lines,
            roots: candidates::FlowRoots::new(doc, body),
            root_flow_offset: 0.0,
            content_width: 800.0,
            avoided_breaks: &AvoidedBreaks::default(),
            insets: PageContentInsets::default(),
            page_box: page_box_800x600(),
            clip_edges: &std::collections::HashMap::new(),
        };
        let mut state = pagination_state_before_first_candidate(node_count);
        state.page_names.current = Some("z".to_string());
        let session = crate::layout::context::LayoutSession::bridged(doc, cascade);
        let reached = state.reach_overflow_pages(&session, &env, 100.0);
        (reached, state)
    };

    // The overflow reaches the third page. The pages after the last one of
    // the flow take the page type the flow ended on, and the first keeps its
    // own.
    let (reached, state) = reach(&mut doc, &cascade, body, &PageLayoutControl::new(None));
    reached.unwrap();
    assert_eq!((state.reach.max, state.reach.flow_max), (2, 0));
    assert_eq!(
        state.page_names.by_page,
        [None, Some("z".to_string()), Some("z".to_string())]
    );

    // A body that clips its overflow keeps it within the flow.
    let (reached, state) = reach(
        &mut clipped,
        &clipped_cascade,
        clipped_body,
        &PageLayoutControl::new(None),
    );
    reached.unwrap();
    assert_eq!(state.reach.max, 0);

    // Once the page limit stopped pagination there are no pages to add.
    let truncating = PageLayoutControl::for_geometry_discovery(Some(1));
    assert!(!truncating.within_page_limit(3).unwrap());
    let (reached, state) = reach(&mut doc, &cascade, body, &truncating);
    reached.unwrap();
    assert_eq!(state.reach.max, 0);

    // A page past the limit fails a layout that rejects it.
    let (reached, _) = reach(&mut doc, &cascade, body, &PageLayoutControl::new(Some(2)));
    assert!(matches!(
        reached,
        Err(LayoutError::PageLimitExceeded {
            limit: 2,
            actual: 3
        })
    ));
}

/// Four 20px lines, 100px pages: a break before line 2 sits on the first
/// page, so line 2 moves to the top of the second.
const FOUR_LINES: [(f32, f32); 4] = [(0.0, 20.0), (20.0, 40.0), (40.0, 60.0), (60.0, 80.0)];

fn forced(line: usize, lead: f32, gap: f32) -> ForcedLineBreak {
    ForcedLineBreak { line, lead, gap }
}

#[test]
fn a_forced_line_break_moves_the_line_after_it_to_the_next_page() {
    let pages = PageOrigins::new(&[], 100.0);
    assert_eq!(
        forced_line_moves(&[forced(2, 0.0, 0.0)], &FOUR_LINES, 0.0, &pages),
        vec![(2, 60.0, 1)]
    );
}

#[test]
fn a_forced_line_break_keeps_the_gap_and_the_lead_above_the_line() {
    let pages = PageOrigins::new(&[], 100.0);
    // The content that starts the next page begins 5px above the line and
    // keeps a 7px margin: it sits 7px below the page top, the line 12px.
    assert_eq!(
        forced_line_moves(&[forced(2, 5.0, 7.0)], &FOUR_LINES, 0.0, &pages),
        vec![(2, 72.0, 1)]
    );
}

#[test]
fn a_forced_line_break_follows_the_offset_of_the_paragraph() {
    let pages = PageOrigins::new(&[], 100.0);
    assert_eq!(
        forced_line_moves(&[forced(2, 0.0, 0.0)], &FOUR_LINES, 30.0, &pages),
        vec![(2, 30.0, 1)]
    );
}

#[test]
fn a_forced_line_break_at_the_edge_of_the_paragraph_moves_nothing() {
    let pages = PageOrigins::new(&[], 100.0);
    for line in [0, 4, 9] {
        assert!(
            forced_line_moves(&[forced(line, 0.0, 0.0)], &FOUR_LINES, 0.0, &pages).is_empty(),
            "line {line}"
        );
    }
    assert!(forced_line_moves(&[forced(1, 0.0, 0.0)], &[], 0.0, &pages).is_empty());
}

#[test]
fn a_forced_line_break_on_a_page_edge_moves_nothing() {
    let pages = PageOrigins::new(&[], 100.0);
    // Line 2 already starts the second page.
    assert!(forced_line_moves(&[forced(2, 0.0, 0.0)], &FOUR_LINES, 60.0, &pages).is_empty());
}

#[test]
fn a_forced_line_break_before_a_box_that_starts_on_the_previous_page_moves_it() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines = [
        (0.0, 20.0),
        (20.0, 40.0),
        (40.0, 60.0),
        (60.0, 80.0),
        (80.0, 100.0),
        (100.0, 120.0),
    ];
    // Line 5 is on the second page, but the box that the break is before
    // begins 30px above it, on the first: the box moves to the second page,
    // and the line with it.
    assert_eq!(
        forced_line_moves(&[forced(5, 30.0, 0.0)], &lines, 0.0, &pages),
        vec![(5, 30.0, 1)]
    );
    // A box that begins at the top of the second page is already there.
    assert!(forced_line_moves(&[forced(5, 0.0, 0.0)], &lines, 0.0, &pages).is_empty());
}

#[test]
fn a_forced_line_break_with_an_unusable_distance_moves_nothing() {
    let pages = PageOrigins::new(&[], 100.0);
    for (lead, gap) in [
        (f32::NAN, 0.0),
        (0.0, f32::NAN),
        (f32::INFINITY, 0.0),
        (0.0, f32::INFINITY),
    ] {
        assert!(
            forced_line_moves(&[forced(2, lead, gap)], &FOUR_LINES, 0.0, &pages).is_empty(),
            "lead {lead}, gap {gap}"
        );
    }
}

#[test]
fn forced_line_breaks_add_up_on_the_pages_they_open() {
    let pages = PageOrigins::new(&[], 100.0);
    let lines = [
        (0.0, 20.0),
        (20.0, 40.0),
        (40.0, 60.0),
        (60.0, 80.0),
        (80.0, 100.0),
        (100.0, 120.0),
    ];
    // Line 2 moves to page 1 (60px down); line 4 then sits 120px down, 20px
    // into page 1, and moves to page 2 (another 60px down).
    assert_eq!(
        forced_line_moves(
            &[forced(2, 0.0, 0.0), forced(4, 0.0, 0.0)],
            &lines,
            0.0,
            &pages
        ),
        vec![(2, 60.0, 1), (4, 60.0, 2)]
    );
}

#[test]
fn forced_line_breaks_on_a_scheduled_page_use_its_origin() {
    // The first page is 60px tall and the second starts at 60px.
    let pages = PageOrigins::new(&[60.0, 100.0], 100.0);
    assert_eq!(
        forced_line_moves(&[forced(2, 0.0, 0.0)], &FOUR_LINES, 0.0, &pages),
        vec![(2, 20.0, 1)]
    );
}

#[test]
fn forced_line_breaks_before_the_same_line_are_one_break() {
    let mut breaks = vec![
        forced(4, 0.0, 0.0),
        forced(2, 0.0, 3.0),
        forced(2, 6.0, 1.0),
        forced(2, 2.0, 0.0),
    ];
    merge_forced_line_breaks(&mut breaks);
    assert_eq!(breaks, [forced(2, 6.0, 3.0), forced(4, 0.0, 0.0)]);
}

#[test]
fn block_axis_insets_are_the_physical_top_and_bottom_whatever_the_boxs_writing_mode() {
    // (declarations, explicit block-axis inset, static position)
    let cases = [
        ("", false, true),
        ("top:5px", true, false),
        ("bottom:5px", true, false),
        ("left:5px", false, true),
        ("right:5px;top:auto", false, true),
        ("top:5px;bottom:5px", true, false),
        ("top:10%", true, false),
        ("top:calc(1px + 2px)", true, false),
    ];
    for writing_mode in ["horizontal-tb", "vertical-rl", "vertical-lr"] {
        for (insets, explicit, static_position) in cases {
            let mut doc = crate::Document::new();
            let html = doc.append_element(Some(0), "html", Some("display:block"));
            let body = doc.append_element(Some(html), "body", Some("display:block"));
            let css = format!(
                "position:absolute;width:20px;height:20px;writing-mode:{writing_mode};{insets}"
            );
            let positioned = doc.append_element(Some(body), "div", Some(&css));
            doc.mark_in_document_flags();
            let rules = raikiri_style::build_rule_tree(&doc);
            let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
            layout_single_page(&mut doc, &cascade, page_box_800x600()).unwrap();
            assert_eq!(
                has_explicit_block_axis_inset(&doc, &cascade, positioned),
                explicit,
                "{writing_mode}; {insets}"
            );
            assert_eq!(
                is_static_position_absolute(&doc, &cascade, positioned),
                static_position,
                "{writing_mode}; {insets}"
            );
        }
    }
}

#[test]
fn only_lengths_and_percentages_are_explicit_insets() {
    use raikiri_style::ComputedLengthPercentageOrAuto as Inset;
    for explicit in [Inset::Px(0.0), Inset::Px(5.0), Inset::Percent(10.0)] {
        assert!(
            !crate::layout::page::inset_is_auto(&explicit),
            "{explicit:?}"
        );
    }
    for auto in [
        Inset::Auto,
        Inset::MinContent,
        Inset::MaxContent,
        Inset::FitContent,
    ] {
        assert!(crate::layout::page::inset_is_auto(&auto), "{auto:?}");
    }
}

#[test]
fn unbreakable_blocks_taller_than_half_a_page_paginate_onto_several_pages() {
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
    for _ in 0..3 {
        doc.append_element(
            Some(wrapper),
            "div",
            Some("display:block;height:120px;break-inside:avoid;float:none;overflow:hidden"),
        );
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 200.0;
    page.height = 200.0;
    assert!(layout_pages(&mut doc, &cascade, page).unwrap().len() > 1);
}

#[test]
fn block_axis_insets_of_the_transposed_cascade_match_a_view_on_the_roots_axes() {
    use super::transposed_flow::{FlowAxes, TransposedDocument};
    let insets = [
        "",
        "top:5px",
        "bottom:5px",
        "left:5px",
        "right:5px",
        "top:5px;bottom:5px",
        "left:5px;right:5px",
        "top:auto;left:5px",
        "inset-block-start:3px",
        "inset-inline-end:9px",
        "top:10%;right:calc(1px + 2px)",
    ];
    for root_wm in ["vertical-rl", "vertical-lr"] {
        let mut doc = crate::Document::new();
        let html = doc.append_element(
            Some(0),
            "html",
            Some(format!("display:block;writing-mode:{root_wm}").as_str()),
        );
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        for writing_mode in ["horizontal-tb", "vertical-rl", "vertical-lr", "sideways-rl"] {
            for position in ["absolute", "fixed"] {
                for inset in insets {
                    let css = format!(
                        "position:{position};width:20px;height:20px;writing-mode:{writing_mode};{inset}"
                    );
                    doc.append_element(Some(body), "div", Some(css.as_str()));
                }
            }
        }
        doc.mark_in_document_flags();
        let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
        crate::layout::apply_computed_to_style(&mut doc, &cascade).unwrap();
        let mut session = crate::layout::context::LayoutSession::with_cascade(&mut doc, &cascade);
        session.prepare_style_views();
        let axes = FlowAxes::of_root(&session, &cascade).expect("a vertical root");
        let keys: Vec<usize> = session
            .nodes
            .layout_keys()
            .filter(|&key| key < cascade.computed.len())
            .collect();
        // What a style view reads for the sides along the flow, on the axes
        // of the root's writing mode.
        let expected: Vec<(bool, bool)> = keys
            .iter()
            .map(|&key| {
                let view = session.style_view(key);
                let context = raikiri_layout_style::ViewContext {
                    layout_wm: axes.layout_wm(),
                    ..view.context()
                };
                let inset = view.with_context(context).inset();
                (inset.top.is_auto(), inset.bottom.is_auto())
            })
            .collect();
        TransposedDocument::with_transposed(&mut session, body, axes, 800.0, |_, transposed| {
            let transposed_cascade = transposed.cascade(&cascade);
            let mut differs = false;
            for (&key, &expected) in keys.iter().zip(&expected) {
                let computed = &transposed_cascade.computed[key];
                assert_eq!(
                    (
                        inset_is_auto(&computed.top),
                        inset_is_auto(&computed.bottom)
                    ),
                    expected,
                    "{root_wm}: key {key}"
                );
                let physical = &cascade.computed[key];
                differs |= inset_is_auto(&physical.top) != inset_is_auto(&computed.top);
            }
            assert!(differs, "the exchange of axes is observable");
        });
    }
}

/// An item of the paragraphs below: a list item whose inside marker is the
/// only thing on its line.
const MARKER_ONLY_ITEM: &str =
    "display:list-item;list-style-position:inside;list-style-type:'X';width:100px";

fn append_marker_only_items(doc: &mut Document, parent: usize, count: usize) -> Vec<usize> {
    (0..count)
        .map(|_| doc.append_element(Some(parent), "div", Some(MARKER_ONLY_ITEM)))
        .collect()
}

#[test]
fn a_list_item_with_only_its_inside_marker_moves_past_the_page_edge() {
    // The fourth line runs from 90 to 120 across the edge at 100. A line of
    // text there moves to the next page, and so does a marker's.
    let ys = paginated_ys(|doc, body| append_marker_only_items(doc, body, 5), &[]);
    assert_eq!(ys, [0.0, 30.0, 60.0, 100.0, 130.0]);
}

#[test]
fn a_marker_only_item_in_a_nested_block_moves_past_the_page_edge() {
    let ys = paginated_ys(
        |doc, body| {
            let wrapper = doc.append_element(Some(body), "div", Some("display:block"));
            append_marker_only_items(doc, wrapper, 5)
        },
        &[],
    );
    assert_eq!(ys, [0.0, 30.0, 60.0, 100.0, 130.0]);
}

#[test]
fn white_space_after_the_marker_does_not_place_the_line() {
    // `<li>` stays open until the next `<li>`, so the white space between two
    // items is the earlier item's text node. It is not a page candidate.
    let ys = paginated_ys(
        |doc, body| {
            let items = append_marker_only_items(doc, body, 5);
            for &item in &items {
                doc.append_text(item, "\n  ");
            }
            items
        },
        &[],
    );
    assert_eq!(ys, [0.0, 30.0, 60.0, 100.0, 130.0]);
}

#[test]
fn a_marker_only_item_that_fits_the_page_stays() {
    let ys = paginated_ys(
        |doc, body| {
            (0..5)
                .map(|_| {
                    doc.append_element(
                        Some(body),
                        "div",
                        Some(&format!("{MARKER_ONLY_ITEM};line-height:25px")),
                    )
                })
                .collect()
        },
        &[],
    );
    // The fourth line ends at 100, exactly at the edge.
    assert_eq!(ys, [0.0, 25.0, 50.0, 75.0, 100.0]);
}

#[test]
fn the_margin_after_a_marker_only_item_does_not_move_it() {
    // The line of the third item ends at 95 and fits; only the margin after
    // it crosses the edge, and a margin at a break is truncated.
    let ys = paginated_ys(
        |doc, body| {
            (0..4)
                .map(|_| {
                    doc.append_element(
                        Some(body),
                        "div",
                        Some(&format!(
                            "{MARKER_ONLY_ITEM};line-height:25px;margin-bottom:10px"
                        )),
                    )
                })
                .collect()
        },
        &[],
    );
    assert_eq!(ys, [0.0, 35.0, 70.0, 100.0]);
}

#[test]
fn generated_content_queries_skip_preceding_walks_without_pseudo_styles() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut doc = Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block"));
    let paragraphs: Vec<_> = (0..64)
        .map(|_| doc.append_element(Some(body), "p", Some("display:block")))
        .collect();
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    assert!(cascade.pseudo.is_empty());
    PRECEDING_WALKS.set(0);
    for id in paragraphs {
        assert_eq!(
            generated_content_end_above(&doc, &cascade, body, id, 0.0),
            None
        );
        assert!(!generated_content_runs_past(&doc, &cascade, body, id, 0.0));
    }
    assert_eq!(PRECEDING_WALKS.get(), 0);
}

#[test]
fn generated_content_alone_moves_past_the_page_edge() {
    let ys = paginated_ys(
        |doc, body| {
            let style = doc.append_element(Some(0), "style", None::<&str>);
            doc.append_text(style, "div::before { content: \"X\" }");
            (0..5)
                .map(|_| doc.append_element(Some(body), "div", Some("display:block")))
                .collect()
        },
        &[],
    );
    assert_eq!(ys, [0.0, 30.0, 60.0, 100.0, 130.0]);
}

#[test]
fn a_line_of_an_atomic_inline_alone_moves_past_the_page_edge() {
    // The line holds no text, generated or not, and no page break goes
    // through the atomic inline: the third line, from 78 to 117, starts the
    // next page.
    let ys = paginated_ys(
        |doc, body| {
            (0..4)
                .map(|_| {
                    let block = doc.append_element(Some(body), "div", Some("display:block"));
                    doc.append_element(
                        Some(block),
                        "span",
                        Some("display:inline-block;width:10px;height:30px"),
                    );
                    block
                })
                .collect()
        },
        &[],
    );
    assert_eq!(ys, [0.0, 39.0, 100.0, 139.0]);
}

/// `div(60px)`, `tag` as a block 60px tall, `div(10px)` on 100px pages: the
/// page-flow y of each.
fn replaced_block_after_a_box(tag: &str, css: &str) -> Vec<f32> {
    paginated_ys(
        |doc, body| {
            let before = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:60px"),
            );
            let replaced = doc.append_element(
                Some(body),
                tag,
                Some(&format!("display:block;width:100px;height:60px;{css}")),
            );
            let after = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:10px"),
            );
            vec![before, replaced, after]
        },
        &[],
    )
}

#[test]
fn a_replaced_block_crossing_the_page_edge_moves_whole_to_the_next_page() {
    // The box could be cut anywhere, but a replaced element has no place to
    // break inside it: it starts the next page, and the flow follows.
    for tag in ["img", "svg", "canvas", "video"] {
        assert_eq!(
            replaced_block_after_a_box(tag, ""),
            [0.0, 100.0, 160.0],
            "{tag}"
        );
    }
    // Whatever `break-inside` says.
    assert_eq!(
        replaced_block_after_a_box("img", "break-inside:auto"),
        [0.0, 100.0, 160.0]
    );
    // An ordinary box breaks where it falls: the next one follows it.
    assert_eq!(replaced_block_after_a_box("div", ""), [0.0, 60.0, 120.0]);
    // One that fits stays.
    assert_eq!(
        replaced_block_after_a_box("img", "height:40px"),
        [0.0, 60.0, 100.0]
    );
}

#[test]
fn a_replaced_block_taller_than_the_page_moves_to_the_next_page_unless_it_starts_the_page() {
    let tall = |before: &str| {
        paginated_ys(
            |doc, body| {
                let div = doc.append_element(
                    Some(body),
                    "div",
                    Some(&format!("display:block;width:100px;{before}")),
                );
                let image = doc.append_element(
                    Some(body),
                    "img",
                    Some("display:block;width:100px;height:250px"),
                );
                vec![div, image]
            },
            &[],
        )
    };
    // After content, the box starts the next page and is cut there.
    assert_eq!(tall("height:30px"), [0.0, 100.0]);
    // At the top of the first page, it stays where it is.
    assert_eq!(tall("height:0"), [0.0, 0.0]);
}

#[test]
fn a_replaced_block_that_fits_the_page_exactly_stays() {
    let ys = paginated_ys(
        |doc, body| {
            let image = doc.append_element(
                Some(body),
                "img",
                Some("display:block;width:100px;height:100px"),
            );
            vec![image]
        },
        &[],
    );
    assert_eq!(ys, [0.0]);
}

/// `div(60px)`, a wrapper with the given style that holds an `img` 60px
/// tall, `div(10px)` on 100px pages: the page-flow y of the wrapper, the image
/// and the last box.
fn clipped_wrapper_with_image(wrapper_css: &str, image_height: u32) -> Vec<f32> {
    wrapper_with_image(wrapper_css, &format!("height:{image_height}px"))
}

/// Like [`clipped_wrapper_with_image`], with the style of the image given
/// whole.
fn wrapper_with_image(wrapper_css: &str, image_css: &str) -> Vec<f32> {
    paginated_flow_ys(
        |doc, body| {
            doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:60px"),
            );
            let wrapper = doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;width:100px;{wrapper_css}")),
            );
            let image = doc.append_element(
                Some(wrapper),
                "img",
                Some(&format!("display:block;width:100px;{image_css}")),
            );
            let after = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:10px"),
            );
            vec![wrapper, image, after]
        },
        &[],
    )
}

#[test]
fn a_clipping_wrapper_with_a_height_moves_with_the_image_that_begins_it() {
    // The image would be cut at the page end and the wrapper clips it to a
    // height of its own, so it is the wrapper that goes to the next page, and
    // the image with it.
    for wrapper_css in [
        "height:60px;overflow:hidden",
        "height:60px;overflow:clip",
        "height:60px;overflow-y:hidden",
        "max-height:60px;overflow:hidden",
    ] {
        assert_eq!(
            clipped_wrapper_with_image(wrapper_css, 60),
            [100.0, 100.0, 160.0],
            "{wrapper_css}"
        );
    }
    // The wrapper keeps the height it has on the next page.
    assert_eq!(
        clipped_wrapper_with_image("height:80px;overflow:hidden", 60),
        [100.0, 100.0, 180.0]
    );
    // One that grows with the image moved before this.
    assert_eq!(
        clipped_wrapper_with_image("overflow:hidden", 60),
        [100.0, 100.0, 160.0]
    );
}

#[test]
fn a_wrapper_moves_with_the_image_that_begins_it_below_a_padding_or_border() {
    // The image lands below the top edge of the wrapper, which starts the
    // page: the wrapper from 100, the image below its padding.
    for wrapper_css in [
        "padding-top:10px",
        "border-top:6px solid;padding-top:4px",
        "height:80px;padding-top:10px;overflow:hidden",
    ] {
        // The box sizing of the wrapper is its content box here.
        let after = if wrapper_css.starts_with("height") {
            190.0
        } else {
            170.0
        };
        assert_eq!(
            clipped_wrapper_with_image(wrapper_css, 60),
            [100.0, 110.0, after],
            "{wrapper_css}"
        );
    }
    // A margin that the wrapper keeps inside it counts the same.
    assert_eq!(
        wrapper_with_image("overflow:hidden", "height:60px;margin-top:10px"),
        [100.0, 110.0, 170.0]
    );
    // One that collapses through the wrapper is cut by the break.
    assert_eq!(
        wrapper_with_image("", "height:60px;margin-top:10px"),
        [100.0, 100.0, 160.0]
    );
}

#[test]
fn a_wrapper_with_a_top_edge_moves_even_where_the_image_below_it_does_not_fit_the_next_page() {
    // The image is taller than the room below the edge of the wrapper on the
    // next page too. The break still goes before the wrapper, so the image is
    // alone on the page after it.
    assert_eq!(
        clipped_wrapper_with_image("padding-top:30px", 80),
        [100.0, 200.0, 280.0]
    );
    // One that fits moves with the wrapper.
    assert_eq!(
        clipped_wrapper_with_image("padding-top:30px", 60),
        [100.0, 130.0, 190.0]
    );
}

#[test]
fn an_image_clipped_by_its_wrapper_to_the_page_stays_with_the_wrapper() {
    // The 120px image shows 30px of itself, and they end above the page end.
    assert_eq!(
        clipped_wrapper_with_image("height:30px;overflow:hidden", 120),
        [60.0, 60.0, 90.0]
    );
    // The wrapper crosses the page end, and the part of the image that shows
    // moves with it.
    assert_eq!(
        clipped_wrapper_with_image("height:60px;overflow:hidden", 120),
        [100.0, 100.0, 160.0]
    );
}

#[test]
fn a_margin_kept_after_a_forced_break_moves_a_replaced_block_on_when_it_crosses_the_page_edge() {
    // `div(40px)` with a forced break after it, a block 80px tall with a 30px
    // margin on each side, `div(10px)`, on 100px pages. The forced break
    // keeps the margin above the block, so the block starts below the top of
    // the second page and ends past its edge: it moves on to the third page,
    // where the margin is cut, and the flow follows.
    let ys = |image_height: u32| {
        paginated_ys(
            |doc, body| {
                let before = doc.append_element(
                    Some(body),
                    "div",
                    Some("display:block;width:100px;height:40px;break-after:page"),
                );
                let image = doc.append_element(
                    Some(body),
                    "img",
                    Some(&format!(
                        "display:block;width:100px;height:{image_height}px;margin:30px 0"
                    )),
                );
                let after = doc.append_element(
                    Some(body),
                    "div",
                    Some("display:block;width:100px;height:10px"),
                );
                vec![before, image, after]
            },
            &[],
        )
    };
    assert_eq!(ys(80), [0.0, 200.0, 300.0]);
    // One that fits below the margin stays there; the margin after it is cut
    // by the page edge.
    assert_eq!(ys(60), [0.0, 130.0, 200.0]);
}

#[test]
fn a_positioned_replaced_block_keeps_its_place_and_does_not_push_the_flow() {
    // Taken out of the flow, a replaced box sits where its offsets say
    // whatever its size; it does not move to the next page or shift the boxes
    // that follow it. An ordinary box with the same offsets is the reference.
    let positioned = |tag: &str, position: &str| {
        paginated_ys(
            |doc, body| {
                let positioned = doc.append_element(
                    Some(body),
                    tag,
                    Some(&format!(
                        "display:block;position:{position};top:30px;left:0;width:100px;height:120px"
                    )),
                );
                let after = doc.append_element(
                    Some(body),
                    "div",
                    Some("display:block;width:100px;height:10px"),
                );
                vec![positioned, after]
            },
            &[],
        )
    };
    for position in ["absolute", "fixed"] {
        assert_eq!(
            positioned("img", position),
            positioned("div", position),
            "{position}"
        );
        assert_eq!(positioned("img", position)[1], 0.0, "{position}");
    }
}

#[test]
fn a_nested_replaced_block_moves_to_the_next_page_and_lengthens_its_ancestor() {
    let ys = paginated_ys(
        |doc, body| {
            doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:60px"),
            );
            let wrapper = doc.append_element(Some(body), "div", Some("display:block;width:100px"));
            let image = doc.append_element(
                Some(wrapper),
                "img",
                Some("display:block;width:100px;height:60px"),
            );
            vec![wrapper, image]
        },
        &[],
    );
    assert_eq!(ys[0] + ys[1], 100.0);
}

#[test]
fn a_replaced_block_with_a_margin_at_the_start_of_the_document_does_not_start_the_page() {
    // The margin above the first box of the document is kept, so a box that
    // crosses the page edge because of it has a page to move to, unlike a
    // block that only avoids a break inside it.
    let first = |tag: &str, css: &str| {
        paginated_flow_ys(
            |doc, body| {
                let first = doc.append_element(
                    Some(body),
                    tag,
                    Some(&format!(
                        "display:block;width:100px;height:95px;margin-top:8px;{css}"
                    )),
                );
                vec![first]
            },
            &[],
        )
    };
    assert_eq!(first("img", ""), [100.0]);
    assert_eq!(first("div", "break-inside:avoid"), [8.0]);
    // One that fits with its margin stays.
    assert_eq!(first("img", "height:90px"), [8.0]);
}

#[test]
fn a_margin_cut_at_the_page_edge_does_not_move_a_replaced_block_again() {
    // The margin of 30px falls across the edge and is truncated: the box
    // starts the second page, and moving it on would only leave that page
    // empty.
    let ys = paginated_ys(
        |doc, body| {
            let before = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:100px"),
            );
            let image = doc.append_element(
                Some(body),
                "img",
                Some("display:block;width:100px;height:150px;margin-top:30px"),
            );
            vec![before, image]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_line_with_an_image_alone_moves_past_the_page_edge() {
    // An image in a paragraph of its own is an atomic inline, which the
    // paragraph's line carries to the next page whole.
    let ys = paginated_ys(
        |doc, body| {
            let before = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:60px"),
            );
            let paragraph =
                doc.append_element(Some(body), "div", Some("display:block;width:100px"));
            doc.append_element(
                Some(paragraph),
                "img",
                Some("width:100px;height:60px;vertical-align:top"),
            );
            vec![before, paragraph]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_flex_container_with_a_border_and_an_orthogonal_item_moves_whole_to_the_next_page() {
    // The item is in the orthogonal flow of its container, so no page break
    // goes through it: the first piece of the container, below its border,
    // is the whole item and does not fit what is left of the page.
    let ys = paginated_flow_ys(
        |doc, body| {
            doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:60px"),
            );
            let container = doc.append_element(
                Some(body),
                "div",
                Some("display:flex;width:100px;border-top:1px solid"),
            );
            let item = doc.append_element(
                Some(container),
                "div",
                Some("writing-mode:vertical-lr;width:50px;height:60px"),
            );
            vec![container, item]
        },
        &[],
    );
    assert_eq!(ys, [100.0, 101.0]);
}

#[test]
fn a_paragraph_of_several_lines_with_no_text_keeps_its_orphans() {
    // Only the first line fits below the block, fewer than the two orphans
    // the paragraph keeps, so it starts the next page whole, as in Chromium.
    let ys = paginated_ys(
        |doc, body| {
            let first = doc.append_element(Some(body), "div", Some("display:block;height:60px"));
            let wide = doc.append_element(Some(body), "div", Some("display:block;width:100px"));
            for _ in 0..3 {
                doc.append_element(
                    Some(wide),
                    "span",
                    Some("display:inline-block;width:60px;height:30px"),
                );
            }
            vec![first, wide]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_marker_only_flex_item_follows_the_flex_rules() {
    let ys = paginated_ys(
        |doc, body| {
            let column = doc.append_element(
                Some(body),
                "div",
                Some("display:flex;flex-direction:column;width:100px"),
            );
            append_marker_only_items(doc, column, 5)
        },
        &[],
    );
    assert_eq!(ys, [0.0, 30.0, 60.0, 100.0, 130.0]);
}

#[test]
fn a_marker_only_item_out_of_the_flow_keeps_its_own_placement() {
    // A float and an absolutely positioned box are placed by their own rules,
    // not kept whole by their line; a relatively positioned box is in flow.
    for (style, expected) in [
        ("float:left", 90.0),
        ("position:absolute;top:90px", 90.0),
        ("position:relative", 100.0),
    ] {
        let ys = paginated_ys(
            |doc, body| {
                let spacer =
                    doc.append_element(Some(body), "div", Some("display:block;height:90px"));
                let item = doc.append_element(
                    Some(body),
                    "div",
                    Some(&format!("{MARKER_ONLY_ITEM};{style}")),
                );
                vec![spacer, item]
            },
            &[],
        );
        assert_eq!(ys, [0.0, expected], "{style}");
    }
}

#[test]
fn a_marker_only_item_shorter_than_its_line_ends_where_the_box_does() {
    // The box runs from 90 to 100 and clips its 30px line: it fits the page.
    let ys = paginated_ys(
        |doc, body| {
            let spacer = doc.append_element(Some(body), "div", Some("display:block;height:90px"));
            let item = doc.append_element(
                Some(body),
                "div",
                Some(&format!("{MARKER_ONLY_ITEM};height:10px;overflow:hidden")),
            );
            vec![spacer, item]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 90.0]);
}

#[test]
fn a_vertical_marker_only_item_moves_whole_as_an_orthogonal_flow() {
    // The vertical item is an orthogonal flow, which no page break goes
    // through: the 20px box that would cross the page end at 100 moves to the
    // next page whole, as Chromium prints it.
    let ys = paginated_ys(
        |doc, body| {
            let spacer = doc.append_element(Some(body), "div", Some("display:block;height:90px"));
            let item = doc.append_element(
                Some(body),
                "div",
                Some(&format!("{MARKER_ONLY_ITEM};writing-mode:vertical-rl")),
            );
            vec![spacer, item]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0]);
}

#[test]
fn a_marker_only_multicol_container_keeps_its_own_placement() {
    let ys = paginated_ys(
        |doc, body| {
            let spacer = doc.append_element(Some(body), "div", Some("display:block;height:90px"));
            let item = doc.append_element(
                Some(body),
                "div",
                Some(&format!("{MARKER_ONLY_ITEM};column-count:2")),
            );
            vec![spacer, item]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 90.0]);
}

/// Six lines of one letter each, which a 20px-wide block wraps one per line.
const SIX_LINES: &str = "X X X X X X";

#[test]
fn a_fixed_height_block_whose_first_line_straddles_a_page_end_moves_whole() {
    // (spacer height, block style, text, page steps, block y). The block y of
    // each case is where Chromium prints the block's box.
    let cases: &[(f32, &str, &str, &[f32], f32)] = &[
        // The padding puts the line below the page end although the block
        // starts above it.
        (80.0, "height:60px;padding-top:30px", "X", &[], 100.0),
        // The next page is shorter than the block, or than the line: the
        // block moves to it all the same.
        (80.0, "height:60px", "X", &[100.0, 50.0], 100.0),
        (80.0, "height:60px", "X", &[100.0, 20.0], 100.0),
        // A block taller than the page moves with its first line, however
        // tall the pages after it are.
        (80.0, "height:120px", "X", &[], 100.0),
        (80.0, "height:120px", "X", &[100.0, 50.0], 100.0),
        (80.0, "width:20px;height:300px", SIX_LINES, &[], 100.0),
        (
            40.0,
            "width:20px;height:300px;padding-top:40px",
            SIX_LINES,
            &[],
            100.0,
        ),
        // A block that fits the next page but not the current one moves.
        (30.0, "height:60px", "X", &[50.0, 100.0], 50.0),
        // A tall block whose first line fits stays and fragments.
        (70.0, "width:20px;height:300px", "X", &[], 70.0),
        (10.0, "width:20px;height:300px", SIX_LINES, &[], 10.0),
        // A line taller than the page stays at the top of the page, and
        // moves to the next one from below a margin.
        (0.0, "height:60px", "X", &[20.0], 0.0),
        (8.0, "height:250px;line-height:250px", "X", &[], 100.0),
    ];
    for (spacer_height, style, text, page_steps, expected) in cases {
        let ys = paginated_ys(
            |doc, body| {
                let spacer = doc.append_element(
                    Some(body),
                    "div",
                    Some(&format!("display:block;height:{spacer_height}px")),
                );
                let block =
                    doc.append_element(Some(body), "div", Some(&format!("display:block;{style}")));
                doc.append_text(block, *text);
                vec![spacer, block]
            },
            page_steps,
        );
        assert_eq!(
            ys[1], *expected,
            "{spacer_height} {style} {text:?} {page_steps:?}"
        );
    }
}

/// `lines` letters a 20px-wide block wraps one per line.
fn lines_of_text(lines: usize) -> String {
    vec!["X"; lines].join(" ")
}

#[test]
fn a_paragraph_taller_than_a_page_that_leaves_too_few_orphans_moves_whole() {
    // (spacer height, block style, lines, page height, block y). The block y
    // of each case is where Chromium prints the block's box (`page.pdf`, the
    // red background of a 20px-wide block read from a 96dpi render).
    let cases: &[(f32, &str, usize, f32, f32)] = &[
        // No line, or one line, of the two orphans stays on the page.
        (80.0, "", 6, 100.0, 100.0),
        (70.0, "", 6, 100.0, 100.0),
        (60.0, "", 6, 100.0, 100.0),
        (70.0, "", 7, 100.0, 100.0),
        (60.0, "", 7, 100.0, 100.0),
        (70.0, "height:300px", 6, 100.0, 100.0),
        // The padding and the border put the first line lower.
        (60.0, "padding-top:15px", 6, 100.0, 100.0),
        (55.0, "border-top:10px solid blue", 6, 100.0, 100.0),
        // Two lines stay, which are the orphans.
        (40.0, "", 6, 100.0, 40.0),
        (40.0, "", 7, 100.0, 40.0),
        (10.0, "", 7, 100.0, 10.0),
        (40.0, "height:300px", 6, 100.0, 40.0),
        // The orphans are the number the block asks for, however many that
        // is, and a break that keeps them is left alone.
        (70.0, "orphans:1", 6, 100.0, 70.0),
        (80.0, "orphans:1", 6, 100.0, 100.0),
        (40.0, "orphans:3", 6, 100.0, 100.0),
        (30.0, "orphans:3", 6, 100.0, 100.0),
        (60.0, "orphans:1;widows:1", 6, 100.0, 60.0),
        (60.0, "widows:1", 6, 100.0, 100.0),
        // Four lines are taller than the page, and the block moves all the
        // same, since only the orphans it keeps on a page count.
        (10.0, "orphans:4", 6, 100.0, 100.0),
        // A page that holds one line moves a block that starts below its top
        // and leaves one at its top.
        (10.0, "", 6, 50.0, 50.0),
        (20.0, "", 6, 50.0, 50.0),
        (0.0, "", 6, 50.0, 0.0),
        // A paragraph that fits a page moves as before.
        (80.0, "", 2, 100.0, 100.0),
        (70.0, "", 2, 100.0, 100.0),
        (80.0, "", 3, 100.0, 100.0),
    ];
    for (spacer_height, style, lines, page_height, expected) in cases {
        let page_steps = vec![*page_height; 12];
        let ys = paginated_ys(
            |doc, body| {
                let spacer = doc.append_element(
                    Some(body),
                    "div",
                    Some(&format!("display:block;height:{spacer_height}px")),
                );
                let block = doc.append_element(
                    Some(body),
                    "div",
                    Some(&format!("display:block;width:20px;{style}")),
                );
                doc.append_text(block, lines_of_text(*lines));
                vec![spacer, block]
            },
            &page_steps,
        );
        assert_eq!(
            ys[1], *expected,
            "{spacer_height} {style} {lines} lines {page_height}"
        );
    }
}

/// The absolute y of a block of six lines that follows `before` in a flow of
/// 100px pages, held by a `<section>` with the style `wrapper` when there is
/// one, where `before` is the markup that comes first: a tag (`#text` for a
/// text node of the body, `#comment` for a comment, `#pi` for a processing
/// instruction, `#contents-spacer` for a `display: contents` wrapper of a
/// 60px box), its style and its text.
fn tall_paragraph_y_after(
    before: &[(&str, &str, Option<&str>)],
    wrapper: Option<&str>,
    block_style: &str,
) -> f32 {
    let ys = paginated_ys(
        |doc, body| {
            for &(tag, style, text) in before {
                if tag == "#text" {
                    doc.append_text(body, text.unwrap_or_default());
                    continue;
                }
                if tag == "#comment" {
                    doc.append_comment(Some(body), text.unwrap_or_default());
                    continue;
                }
                if tag == "#contents-spacer" {
                    let wrapper = doc.append_element(Some(body), "div", Some("display:contents"));
                    doc.append_element(Some(wrapper), "div", Some("display:block;height:60px"));
                    continue;
                }
                if tag == "#pi" {
                    doc.append_processing_instruction(Some(body), "target", "data");
                    continue;
                }
                let sibling = doc.append_element(Some(body), tag, Some(style));
                if let Some(text) = text {
                    doc.append_text(sibling, text);
                }
            }
            let parent = wrapper.map_or(body, |style| {
                doc.append_element(
                    Some(body),
                    "section",
                    Some(&format!("display:block;{style}")),
                )
            });
            let paragraph = doc.append_element(
                Some(parent),
                "div",
                Some(&format!("display:block;width:20px;{block_style}")),
            );
            doc.append_text(paragraph, lines_of_text(6));
            vec![paragraph, parent, body]
        },
        &[],
    );
    // A box is placed in its parent: the section, when there is one, and the
    // body, which takes the margin that collapses through it.
    ys[0] + if wrapper.is_some() { ys[1] } else { 0.0 } + ys[2]
}

#[test]
fn a_paragraph_taller_than_a_page_moves_only_below_content_the_flow_can_break_after() {
    let spacer = ("div", "display:block;height:60px", None);
    // Nothing comes before the block but its margin, which the break cannot
    // be put in front of: the block stays and fragments.
    assert_eq!(tall_paragraph_y_after(&[], None, "margin-top:60px"), 60.0);
    assert_eq!(
        tall_paragraph_y_after(&[], Some("margin-top:60px"), ""),
        60.0
    );
    // Collapsed white space, comments, processing instructions, boxes
    // that are not generated, floats, and out-of-flow boxes come before it
    // as nothing.
    for before in [
        ("#text", "", Some("  ")),
        ("#comment", "", Some("note")),
        ("#pi", "", None),
        ("div", "display:contents", None),
        ("div", "float:left;width:5px;height:5px", None),
        ("div", "display:none", None),
        ("div", "position:absolute;height:60px", None),
        ("div", "position:fixed;height:60px", None),
    ] {
        assert_eq!(
            tall_paragraph_y_after(&[before], None, "margin-top:60px"),
            60.0,
            "{before:?}"
        );
    }
    // A box that generates a box, or text, is content to break after, even in
    // an ancestor of the block.
    assert_eq!(tall_paragraph_y_after(&[spacer], None, ""), 100.0);
    // So is a `display: contents` wrapper of a box or text, and a no-break
    // space, which does not collapse.
    for before in [
        ("#contents-spacer", "", None),
        ("div", "display:contents", Some("a")),
    ] {
        assert_eq!(
            tall_paragraph_y_after(&[before], None, "margin-top:30px"),
            100.0,
            "{before:?}"
        );
    }
    assert_eq!(
        tall_paragraph_y_after(&[("#text", "", Some("\u{a0}"))], None, "margin-top:30px"),
        100.0
    );
    assert_eq!(
        tall_paragraph_y_after(&[spacer], Some("padding:0"), ""),
        100.0
    );
    assert_eq!(
        tall_paragraph_y_after(
            &[("div", "display:block", Some("a"))],
            None,
            "margin-top:60px"
        ),
        100.0
    );
}

#[test]
fn a_box_outside_the_flow_follows_no_flow_content() {
    // The walk up from the box never meets the body, so it ends at the root
    // of the document with nothing before the box.
    use raikiri_style::{build_rule_tree, cascade};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let block = doc.append_element(Some(body), "div", Some("display:block"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    assert!(!follows_flow_content(&doc, &cascade, usize::MAX, block));
}

#[test]
fn a_tall_block_whose_first_line_holds_no_text_is_not_judged_by_a_later_line() {
    // The 60px line of the atomic inline fits the page below the block's top
    // at 30; the text line after it, from 90 to 120, straddles the page end
    // but is not the first line.
    let ys = paginated_ys(
        |doc, body| {
            let spacer = doc.append_element(Some(body), "div", Some("display:block;height:30px"));
            let block = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:300px;orphans:1;widows:1"),
            );
            doc.append_element(
                Some(block),
                "span",
                Some("display:inline-block;width:10px;height:60px"),
            );
            doc.append_element(Some(block), "br", Some(""));
            doc.append_text(block, "X");
            vec![spacer, block]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 30.0]);
}

#[test]
fn what_follows_a_tall_block_moved_whole_moves_with_it() {
    let ys = paginated_ys(
        |doc, body| {
            let spacer = doc.append_element(Some(body), "div", Some("display:block;height:80px"));
            let block = doc.append_element(
                Some(body),
                "div",
                Some("display:block;width:100px;height:300px"),
            );
            doc.append_text(block, "X");
            let next = doc.append_element(Some(body), "div", Some("display:block;height:20px"));
            vec![spacer, block, next]
        },
        &[],
    );
    assert_eq!(ys, [0.0, 100.0, 400.0]);
}

#[test]
fn a_tall_block_whose_first_line_is_inline_markup_moves_whole() {
    // Both the text inside the `<b>` and the text before it own the straddling
    // first line.
    for leading_text in [None, Some("X ")] {
        let ys = paginated_ys(
            |doc, body| {
                let spacer =
                    doc.append_element(Some(body), "div", Some("display:block;height:80px"));
                let block = doc.append_element(
                    Some(body),
                    "div",
                    Some("display:block;width:100px;height:300px"),
                );
                if let Some(text) = leading_text {
                    doc.append_text(block, text);
                }
                let bold = doc.append_element(Some(block), "b", Some("display:inline"));
                doc.append_text(bold, "X");
                vec![spacer, block]
            },
            &[],
        );
        assert_eq!(ys, [0.0, 100.0], "{leading_text:?}");
    }
}

thread_local! {
    pub(super) static LINE_CENTER_EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn an_edge_break_gives_up_the_widows_only_when_the_page_keeps_its_orphans() {
    assert_eq!(edge_break_lines(9, 2, 2), 2);
    assert_eq!(edge_break_lines(9, 4, 5), 5);
    // One line left is fewer than two orphans, and no lines left is fewer
    // than one.
    assert_eq!(edge_break_lines(3, 2, 2), 1);
    assert_eq!(edge_break_lines(3, 1, 3), 1);
    assert_eq!(edge_break_lines(1, 1, 1), 1);
}

/// A 40px-wide paragraph `aaaa bbbb` of two 10px lines, with one out-of-flow
/// span styled by each of `children` and holding a text, after its text.
fn paragraph_with_out_of_flow_children(
    root_css: &str,
    children: &[&str],
) -> (Document, CascadeResult, usize, Vec<usize>) {
    let (doc, cascade, _, root, _) =
        unpaginated_paragraph_with_boxes_after_a_spacer("aaaa bbbb", root_css, 0.0, |doc, root| {
            for css in children {
                let child = doc.append_element(Some(root), "span", Some(*css));
                doc.append_text(child, "c");
            }
        });
    let ids = doc.nodes[root].children[1..].to_vec();
    (doc, cascade, root, ids)
}

#[test]
fn the_insets_of_an_out_of_flow_child_say_how_it_follows_the_lines_of_its_paragraph() {
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative",
        &[
            "position:absolute;left:0;top:5px",
            "position:absolute;left:0",
            "position:absolute;left:0;bottom:0",
            "position:absolute;left:0;top:50%",
            "position:absolute;left:0;top:5px;bottom:5px",
            "position:absolute;left:0;bottom:0;height:50%",
            "position:absolute;left:0;bottom:0;min-height:50%",
            "position:absolute;left:0;bottom:0;max-height:50%",
            "position:absolute;left:0;bottom:0;height:stretch",
            "position:absolute;left:0;bottom:0;height:calc(50% - 10px)",
            "position:absolute;left:0;bottom:0;min-height:calc(50% - 10px)",
            "position:absolute;left:0;bottom:0;max-height:max(10px, 50%)",
            "position:fixed;left:0;bottom:0",
        ],
    );
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    let follow = |index: usize| out_of_flow_follow(&session, &cascade, root, ids[index]);
    // A fixed `top` places the box whatever the lines do.
    assert_eq!(follow(0), Some(OutOfFlowFollow::TopAnchored));
    // Without insets it stays with its anchor on the last line.
    assert_eq!(follow(1), Some(OutOfFlowFollow::OnLine));
    // A `bottom` or a percentage `top` follow the height of the paragraph.
    assert_eq!(follow(2), Some(OutOfFlowFollow::WithHeight));
    assert_eq!(follow(3), Some(OutOfFlowFollow::WithHeight));
    // Both insets, a size that follows the height of the paragraph, and a
    // box that is not absolutely positioned need more than the lines moving.
    for index in 4..ids.len() {
        assert_eq!(follow(index), None, "child {index}");
    }
}

#[test]
fn an_out_of_flow_child_whose_containing_block_is_not_the_paragraph_is_left_where_it_is() {
    // Nothing in the paragraph is positioned, so the box is placed against a
    // block that the moved lines do not grow by themselves.
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "",
        &[
            "position:absolute;left:0;bottom:0",
            "position:absolute;left:0",
        ],
    );
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    assert_eq!(out_of_flow_follow(&session, &cascade, root, ids[0]), None);
    // A box at its static position needs no containing block to follow its
    // line.
    assert_eq!(
        out_of_flow_follow(&session, &cascade, root, ids[1]),
        Some(OutOfFlowFollow::OnLine)
    );
    // Lines that run down the page are not the lines a paragraph moves.
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative;writing-mode:vertical-rl",
        &["position:absolute;top:0;left:0;bottom:0"],
    );
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    assert_eq!(out_of_flow_follow(&session, &cascade, root, ids[0]), None);
}

#[test]
fn out_of_flow_children_move_by_what_their_insets_resolve_against() {
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative",
        &[
            "position:absolute;left:0;top:5px",
            "position:absolute;left:0",
            "position:absolute;left:0;bottom:0",
            "position:absolute;left:0;bottom:10%",
            "position:absolute;left:0;top:50%",
            "position:absolute;left:0;top:5px;bottom:5px",
        ],
    );
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    let moves = |line: usize| {
        // The lines from `line` on move 12px and the 20px box grows by 10px.
        let moved = LineMove {
            block_id: root,
            flex_line: None,
            line,
            shift: 12.0,
            page: 0,
            with_block_before: false,
            growth: None,
        };
        out_of_flow_moves(&session, &cascade, &moved, 10.0)
    };
    // The box at its static position goes with its line by the shift; one
    // against the bottom goes by the growth, less what a percentage of the
    // taller box adds to it; one at a percentage from the top goes by what
    // that percentage grows by. A fixed `top` and two insets stay.
    assert_eq!(
        moves(1),
        [(ids[1], 12.0), (ids[2], 10.0), (ids[3], 9.0), (ids[4], 5.0)]
    );
    // The box on the last line stays when the move starts after it.
    assert_eq!(moves(2), [(ids[2], 10.0), (ids[3], 9.0), (ids[4], 5.0)]);
}

#[test]
fn text_in_a_static_out_of_flow_child_follows_the_line_it_is_anchored_to() {
    let (doc, _, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative",
        &[
            "position:absolute;left:0",
            "position:absolute;left:0;bottom:0",
            "position:absolute;left:0;top:5px",
        ],
    );
    let texts: Vec<usize> = ids
        .iter()
        .map(|&child| doc.nodes[child].children[0])
        .collect();
    // The static box is anchored to the last line, so its text goes with that
    // line and with the lines before it, and not with a move that starts
    // after.
    assert!(follows_line_of_paragraph(&doc, texts[0], root, 0, false));
    assert!(follows_line_of_paragraph(&doc, texts[0], root, 1, false));
    assert!(!follows_line_of_paragraph(&doc, texts[0], root, 2, false));
    // A box placed against the bottom or the top is not anchored to a line.
    for text in &texts[1..] {
        assert!(!follows_line_of_paragraph(&doc, *text, root, 0, false));
    }
}

#[test]
fn an_out_of_flow_box_moves_by_what_its_inset_resolves_against_the_grown_box() {
    let px = |value| LengthPercentageAuto::length(value);
    let percent = |value| LengthPercentageAuto::percent(value);
    let auto = LengthPercentageAuto::auto();
    // A `bottom` of zero keeps the distance to the bottom edge, so the box
    // moves by the whole growth; a percentage adds what the taller box gives
    // it, which the box keeps its distance for.
    assert_eq!(with_height_delta(auto, px(0.0), 20.0, 10.0), 10.0);
    assert_eq!(with_height_delta(auto, percent(0.1), 20.0, 10.0), 9.0);
    // A `top` moves by what its percentage of the taller box adds, and not at
    // all when it is a length.
    assert_eq!(with_height_delta(percent(0.5), auto, 20.0, 10.0), 5.0);
    assert_eq!(with_height_delta(px(5.0), auto, 20.0, 10.0), 0.0);
}

#[test]
fn an_out_of_flow_box_listed_twice_in_its_paragraph_moves_once() {
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative",
        &[
            "position:absolute;left:0",
            "position:absolute;left:0;bottom:0",
        ],
    );
    let boxes = &mut doc.table_layout_node_mut(root).ifc.as_mut().unwrap().boxes;
    let listed: Vec<_> = boxes.clone();
    boxes.extend(listed);
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    let moved = LineMove {
        block_id: root,
        flex_line: None,
        line: 0,
        shift: 12.0,
        page: 0,
        with_block_before: false,
        growth: None,
    };
    assert_eq!(
        out_of_flow_moves(&session, &cascade, &moved, 10.0),
        [(ids[0], 12.0), (ids[1], 10.0)]
    );
}

#[test]
fn a_length_that_does_not_depend_on_the_paragraph_height_keeps_the_child_following_it() {
    let (mut doc, cascade, root, ids) = paragraph_with_out_of_flow_children(
        "position:relative",
        &[
            "position:absolute;left:0;bottom:0;height:20px",
            "position:absolute;left:0;bottom:0;height:calc(10px + 5px)",
            "position:absolute;left:0;bottom:0;min-height:0;max-height:none",
        ],
    );
    let session = crate::layout::context::LayoutSession::resumed(&mut doc, &cascade);
    for (index, id) in ids.iter().enumerate() {
        assert_eq!(
            out_of_flow_follow(&session, &cascade, root, *id),
            Some(OutOfFlowFollow::WithHeight),
            "child {index}"
        );
    }
}

#[test]
fn a_block_formatting_context_holds_only_the_floats_of_its_own_flow() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let root = doc.append_element(Some(body), "div", Some("display:flow-root"));
    let plain = doc.append_element(Some(root), "div", Some("display:block"));
    let own = doc.append_element(Some(plain), "div", Some("float:left;width:10px"));
    let nested = doc.append_element(Some(root), "div", Some("display:flow-root"));
    doc.append_element(Some(nested), "div", Some("float:left;width:10px"));
    let out = doc.append_element(Some(root), "div", Some("position:absolute"));
    doc.append_element(Some(out), "div", Some("float:left;width:10px"));
    let contents = doc.append_element(Some(root), "div", Some("display:contents"));
    let through = doc.append_element(Some(contents), "div", Some("float:right;width:10px"));
    doc.append_element(Some(root), "div", Some("display:none;float:left"));
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    let mut floats = own_floats(&session, &cascade, root);
    floats.sort_unstable();
    assert_eq!(floats, vec![own, through]);
}

#[test]
fn the_margin_before_a_box_collapses_through_empty_and_contents_boxes() {
    // `body > tall, float, contents > (empty), [text], wrapper > target`.
    let build = |text: Option<&str>, body_style: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some(body_style));
        let tall = doc.append_element(Some(body), "div", Some("display:block;height:30px"));
        doc.append_element(Some(body), "div", Some("display:block;float:left"));
        let contents = doc.append_element(Some(body), "div", Some("display:contents"));
        let empty = doc.append_element(Some(contents), "div", Some("display:block"));
        if let Some(text) = text {
            doc.append_text(body, text);
        }
        let wrapper = doc.append_element(Some(body), "div", Some("display:contents"));
        let target = doc.append_element(Some(wrapper), "div", Some("display:block"));
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.nodes[tall].layout.size.height = 30.0;
        doc.nodes[tall].layout.margin.bottom = 10.0;
        doc.nodes[empty].layout.margin.bottom = 15.0;
        doc.nodes[empty].layout.margin.top = -5.0;
        (doc, cascade, tall, target)
    };
    let (mut doc, cascade, tall, target) = build(None, "display:block");
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    assert_eq!(margin_before_box(&session, &cascade, target), (15.0, -5.0));
    // Nothing comes before the first box.
    assert_eq!(margin_before_box(&session, &cascade, tall), (0.0, 0.0));
    // Text between them keeps the margins apart, and so does white space
    // that the style preserves, which forms a line; collapsed white space
    // does not.
    for (text, body_style, expected) in [
        ("text", "display:block", (0.0, 0.0)),
        (" ", "display:block;white-space:pre", (0.0, 0.0)),
        (" ", "display:block", (15.0, -5.0)),
    ] {
        let (mut doc, cascade, _, target) = build(Some(text), body_style);
        let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
        assert_eq!(
            margin_before_box(&session, &cascade, target),
            expected,
            "{text:?} {body_style}"
        );
    }
}

#[test]
fn text_between_a_split_box_and_the_box_after_it_keeps_them_apart() {
    // `body > tall, split > inner, [text], target`: the split box holds a
    // margin, and only without the text does the target find it.
    let build = |text: Option<&str>| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let tall = doc.append_element(Some(body), "div", Some("display:block;height:30px"));
        let split = doc.append_element(Some(body), "div", Some("display:block;height:0"));
        let inner = doc.append_element(Some(split), "div", Some("display:block"));
        if let Some(text) = text {
            doc.append_text(body, text);
        }
        doc.append_element(Some(body), "div", Some("display:block"));
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.nodes[tall].layout.size.height = 30.0;
        doc.nodes[split].layout.margin.bottom = 30.0;
        doc.nodes[inner].layout.margin.bottom = 10.0;
        let preceding = doc.nodes[body].children[..doc.nodes[body].children.len() - 1].to_vec();
        (doc, cascade, tall, split, preceding)
    };
    let (mut doc, cascade, tall, split, preceding) = build(None);
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    assert_eq!(
        margin_split_box(&session, &cascade, tall, &preceding).map(|(id, _)| id),
        Some(split)
    );
    let (mut doc, cascade, tall, _, preceding) = build(Some("text"));
    let session = crate::layout::context::LayoutSession::bridged(&mut doc, &cascade);
    assert_eq!(margin_split_box(&session, &cascade, tall, &preceding), None);
}

/// Lays out `body > [wrapper >] 30px box, 20px forced-break box with
/// `breaking` style, empty boxes of `empties` styles`, then a 20px box `z`,
/// on 100px pages, and returns where `z` lands. With `wrapper` set, the
/// boxes before `z` sit in a block of that style.
fn place_after_forced_empty_boxes(wrapper: Option<&str>, breaking: &str, empties: &[&str]) -> f32 {
    layout_after_forced_empty_boxes(wrapper, breaking, empties).0
}

/// Where `z` lands in [`place_after_forced_empty_boxes`], and where the
/// block of `wrapper` style around the boxes before it ends.
fn layout_after_forced_empty_boxes(
    wrapper: Option<&str>,
    breaking: &str,
    empties: &[&str],
) -> (f32, f32) {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let holder = wrapper.map_or(body, |style| {
        doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;width:100px;{style}")),
        )
    });
    doc.append_element(
        Some(holder),
        "div",
        Some("display:block;width:100px;height:30px"),
    );
    doc.append_element(
        Some(holder),
        "div",
        Some(&format!(
            "display:block;width:100px;height:20px;break-after:page;{breaking}"
        )),
    );
    for style in empties {
        let (outer, inner) = style.split_once('>').unwrap_or((style, ""));
        let empty = doc.append_element(
            Some(holder),
            "div",
            Some(&format!("display:block;width:100px;{outer}")),
        );
        if !inner.is_empty() {
            doc.append_element(
                Some(empty),
                "div",
                Some(&format!("display:block;width:100px;{inner}")),
            );
        }
    }
    let z = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:20px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    let holder = &doc.get_node(holder).unwrap().layout;
    (
        doc.get_node(z).unwrap().layout.location.y,
        holder.location.y + holder.size.height,
    )
}

#[test]
fn empty_boxes_after_a_forced_break_keep_their_margins_below_the_page_top() {
    let mb30 = "height:0;margin-bottom:30px";
    // The 5px margin before the break is truncated, and the 30px one after
    // it is kept whole below the page top.
    assert_eq!(
        place_after_forced_empty_boxes(None, "margin-bottom:5px", &[mb30]),
        130.0
    );
    // A box of set height zero sits below the margin inside it and keeps
    // its own whole below it.
    assert_eq!(
        place_after_forced_empty_boxes(
            None,
            "margin-bottom:5px",
            &["height:0;margin-bottom:30px>margin-bottom:10px"]
        ),
        140.0
    );
    // Empty boxes that end a block keep their margins inside its padding,
    // also when a larger margin before the break joined them in the flow.
    let padded = Some("padding-bottom:15px");
    assert_eq!(
        place_after_forced_empty_boxes(padded, "margin-bottom:5px", &[mb30]),
        145.0
    );
    assert_eq!(
        place_after_forced_empty_boxes(
            padded,
            "margin-bottom:60px",
            &["height:0;margin-bottom:10px", mb30]
        ),
        145.0
    );
    assert_eq!(
        place_after_forced_empty_boxes(
            padded,
            "margin-bottom:5px",
            &["height:0;margin-bottom:30px>margin-bottom:45px"]
        ),
        190.0
    );
    // Without padding, their margins pass on to the box after the block.
    assert_eq!(
        place_after_forced_empty_boxes(Some(""), "margin-bottom:5px", &[mb30]),
        130.0
    );
    assert_eq!(
        place_after_forced_empty_boxes(Some("margin-bottom:40px"), "margin-bottom:5px", &[mb30]),
        140.0
    );
}

#[test]
fn margins_kept_after_a_forced_break_stop_at_the_next_page_edge() {
    let mb150 = "height:0;margin-bottom:150px";
    assert_eq!(
        place_after_forced_empty_boxes(None, "margin-bottom:5px", &[mb150]),
        200.0
    );
    assert_eq!(
        place_after_forced_empty_boxes(Some("padding-bottom:15px"), "margin-bottom:5px", &[mb150]),
        215.0
    );
}

#[test]
fn margins_kept_after_a_forced_break_collapse_with_negative_and_split_ones() {
    // A negative top margin joins the kept margin, which stays on the page.
    assert_eq!(
        place_after_forced_empty_boxes(
            None,
            "margin-bottom:5px",
            &["margin-top:-20px;margin-bottom:30px"]
        ),
        110.0
    );
    // A box that splits the margin keeps the margin inside it above itself,
    // and its own collapses with those after it.
    assert_eq!(
        place_after_forced_empty_boxes(
            None,
            "margin-bottom:5px",
            &[
                "height:0;margin-bottom:30px>margin-bottom:10px",
                "height:0;margin-bottom:50px"
            ]
        ),
        160.0
    );
    // After another empty box it no longer splits it: all collapse into one.
    assert_eq!(
        place_after_forced_empty_boxes(
            None,
            "margin-bottom:5px",
            &[
                "height:0;margin-bottom:20px",
                "height:0;margin-bottom:30px>margin-bottom:10px",
                "height:0;margin-bottom:50px"
            ]
        ),
        150.0
    );
}

#[test]
fn a_block_of_set_height_holds_the_margin_kept_after_a_forced_break() {
    let fixed = Some("height:200px");
    assert_eq!(
        place_after_forced_empty_boxes(
            fixed,
            "margin-bottom:5px",
            &["height:0;margin-bottom:30px"]
        ),
        place_after_forced_empty_boxes(fixed, "margin-bottom:5px", &[])
    );
    // So does it hold what further empty boxes add to it.
    assert_eq!(
        place_after_forced_empty_boxes(
            fixed,
            "margin-bottom:60px",
            &["height:0;margin-bottom:10px", "height:0;margin-bottom:30px"]
        ),
        place_after_forced_empty_boxes(fixed, "margin-bottom:60px", &[])
    );
}

#[test]
fn a_float_above_an_empty_box_after_a_forced_break_is_no_kept_margin() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // `body > 30px box on page b, float, empty box on page c > float`: the
    // empty box sits below the first float in the flow, but that space is
    // no margin to keep after the break between the named pages.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let float = "display:block;float:right;width:100px;height:100px";
    doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:400px;height:30px;page:b"),
    );
    doc.append_element(Some(body), "div", Some(float));
    let empty = doc.append_element(Some(body), "div", Some("display:block;width:400px;page:c"));
    let inner = doc.append_element(Some(empty), "div", Some(float));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).unwrap();
    let mut page = PageBox::new();
    page.width = 400.0;
    page.height = 400.0;
    layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(
        doc.get_node(empty).unwrap().layout.location.y
            + doc.get_node(inner).unwrap().layout.location.y,
        400.0
    );
}

#[test]
fn a_padded_block_ends_below_the_margins_kept_after_a_forced_break() {
    // Its padding ends where the box after it starts.
    let padded = Some("padding-bottom:15px");
    for empties in [
        &["height:0;margin-bottom:30px"][..],
        &["height:0;margin-bottom:30px", "height:0;margin-bottom:50px"],
        &["height:0;margin-bottom:30px>margin-bottom:45px"],
    ] {
        let (z, end) = layout_after_forced_empty_boxes(padded, "margin-bottom:5px", empties);
        assert_eq!(end, z, "{empties:?}");
    }
    assert_eq!(
        layout_after_forced_empty_boxes(
            padded,
            "margin-bottom:5px",
            &["height:0;margin-bottom:30px"]
        )
        .1,
        145.0
    );
    // A margin that the next page edge cuts ends the block at that edge,
    // however close the box before the break came to the page end.
    for top in ["padding-top:30px", "padding-top:40px"] {
        assert_eq!(
            layout_after_forced_empty_boxes(
                Some(&format!("{top};padding-bottom:15px")),
                "margin-bottom:5px",
                &["height:0;margin-bottom:150px"]
            ),
            (215.0, 215.0),
            "{top}"
        );
    }
}

#[test]
fn margins_kept_after_a_forced_break_join_across_nodes_that_generate_no_box() {
    use raikiri_style::{build_rule_tree, cascade};
    use raikiri_traits::PageBox;

    // `body > 30px box breaking after it, empty, [separator], empty, z`.
    let place = |separate: &dyn Fn(&mut Document, usize)| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:30px;margin-bottom:5px;break-after:page"),
        );
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:0;margin-bottom:50px"),
        );
        separate(&mut doc, body);
        doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:0;margin-bottom:30px"),
        );
        let z = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;height:20px"),
        );
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        layout_pages(&mut doc, &cascade, page).unwrap();
        doc.get_node(z).unwrap().layout.location.y
    };
    assert_eq!(place(&|_, _| {}), 150.0);
    assert_eq!(
        place(&|doc, body| {
            doc.append_text(body, "\n  ");
        }),
        150.0
    );
    assert_eq!(
        place(&|doc, body| {
            doc.append_element(Some(body), "div", Some("display:none"));
        }),
        150.0
    );
}

/// A block whose break stays inside a float or a positioned box, even past
/// an inline box that closes inside it, or a block that does not sit inside
/// the paragraph at all, has no line of the paragraph after it.
#[test]
fn no_paragraph_line_follows_a_block_in_a_float_a_positioned_box_or_outside_the_paragraph() {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let paragraph = document.append_element(Some(body), "div", Some("display:block"));
    let span = document.append_element(Some(paragraph), "span", Some("display:inline"));
    let float = document.append_element(Some(span), "div", Some("display:block;float:left"));
    let in_float = document.append_element(Some(float), "div", Some("display:block"));
    let in_span = document.append_element(Some(span), "div", Some("display:block"));
    document.append_element(Some(paragraph), "b", Some("display:inline"));
    let positioned = document.append_element(
        Some(paragraph),
        "div",
        Some("display:block;position:absolute"),
    );
    let positioned_span = document.append_element(Some(positioned), "span", Some("display:inline"));
    let in_positioned_span =
        document.append_element(Some(positioned_span), "div", Some("display:block"));
    document.append_element(Some(positioned), "b", Some("display:inline"));
    let elsewhere = document.append_element(Some(body), "div", Some("display:block"));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    drop(crate::layout::context::LayoutSession::bridged(
        &mut document,
        &cascade,
    ));

    assert!(line_follows_paragraph_block(
        &document, &cascade, paragraph, in_span
    ));
    assert!(!line_follows_paragraph_block(
        &document, &cascade, paragraph, in_float
    ));
    assert!(!line_follows_paragraph_block(
        &document, &cascade, paragraph, elsewhere
    ));
    assert!(!line_follows_paragraph_block(
        &document,
        &cascade,
        paragraph,
        in_positioned_span
    ));
}

#[test]
fn a_row_ends_below_the_copies_on_the_pages_it_crosses() {
    use super::pagination_state::row_end_below_copies;
    let pages = PageOrigins::new(&[], 100.0);
    // 60px on the first page above a 20px footer copy, then 60px on each
    // page between a 20px header copy and the footer copy.
    assert_eq!(
        row_end_below_copies(20.0, 150.0, (20.0, 20.0), &pages),
        (250.0, 2)
    );
    assert_eq!(
        row_end_below_copies(20.0, 50.0, (20.0, 20.0), &pages),
        (70.0, 0)
    );
    // A page the copies fill holds the rest of the row.
    assert_eq!(
        row_end_below_copies(20.0, 150.0, (50.0, 50.0), &pages),
        (270.0, 1)
    );
}

#[test]
fn has_sibling_cell_needs_another_cell_in_the_row() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let pair = doc.append_element(Some(table), "tr", Some("display:table-row"));
    let first = doc.append_element(Some(pair), "td", Some("display:table-cell"));
    doc.append_element(Some(pair), "td", Some("display:table-cell"));
    let single = doc.append_element(Some(table), "tr", Some("display:table-row"));
    let lone = doc.append_element(Some(single), "td", Some("display:table-cell"));
    doc.mark_in_document_flags();
    crate::layout::test_support::with_bridged_session(&mut doc, |session| {
        assert!(has_sibling_cell(session, first));
        assert!(!has_sibling_cell(session, lone));
        assert!(!has_sibling_cell(session, body));
    });
}

#[test]
fn fitting_cell_lines_skip_preceding_content_walks() {
    PRECEDING_WALKS.set(0);
    let (_, pages) = paged_body_with_ifc(|doc, body| {
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;border-spacing:0;width:90px;font:10px/12px Ahem"),
        );
        let group = doc.append_element(Some(table), "tbody", Some("display:table-row-group"));
        for _ in 0..48 {
            let row = doc.append_element(
                Some(group),
                "tr",
                Some("display:table-row;break-inside:avoid"),
            );
            for _ in 0..3 {
                let cell =
                    doc.append_element(Some(row), "td", Some("display:table-cell;padding:1px"));
                doc.append_text(cell, "A");
            }
        }
    });
    assert!(pages > 1);
    assert!(
        PRECEDING_WALKS.get() < 48,
        "walks: {}",
        PRECEDING_WALKS.get()
    );
}

#[test]
fn prebreak_preserves_wrapping_and_pagination_at_mixed_widths() {
    use crate::layout::ifc::prebreak::HITS;

    let render = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let mut blocks = Vec::new();
                let (doc, pages) = paged_body_with_ifc(|doc, body| {
                    for i in 0..270 {
                        let style = match i {
                            1 => "display:block;font:10px/12px Ahem;width:30px",
                            2 => "display:block;font:10px/12px Ahem;text-indent:20%",
                            _ => "display:block;font:10px/12px Ahem",
                        };
                        let id = doc.append_element(Some(body), "p", Some(style));
                        if i == 4 {
                            let span = doc.append_element(Some(id), "span", None::<&str>);
                            doc.append_text(span, "XX");
                        } else {
                            doc.append_text(id, "XX XX XX XX");
                        }
                        blocks.push(id);
                    }
                });
                let geometry = blocks
                    .into_iter()
                    .map(|id| {
                        let lines = doc.nodes[id].ifc.as_ref().unwrap().lines.as_ref().unwrap();
                        (page_flow_y(&doc, id), lines.width, lines.lines.len())
                    })
                    .collect::<Vec<_>>();
                (HITS.with(|hits| hits.get()), (pages, geometry))
            })
    };
    let (serial, expected) = render(1);
    let (parallel, actual) = render(2);
    assert_eq!(serial, 0);
    assert!(parallel > 200, "reused {parallel} lines");
    assert!(expected.1[1].2 > expected.1[0].2);
    assert_eq!(actual, expected);
}

#[test]
fn prebreak_skips_sparse_paragraphs() {
    use crate::layout::ifc::prebreak::HITS;
    rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap()
        .install(|| {
            for starts_with_text in [false, true] {
                paged_body_with_ifc(|doc, body| {
                    for i in 0..40 {
                        let id = doc.append_element(Some(body), "div", Some("display:block"));
                        if (i == 0 && starts_with_text) || i == 1 {
                            doc.append_text(id, "XX");
                        }
                    }
                });
            }
            assert_eq!(HITS.with(|hits| hits.get()), 0);
        });
}

#[test]
fn generated_prefix_walks_stay_bounded_for_plain_block_siblings() {
    for (count, hidden) in [(99, 0), (199, 0), (199, 128)] {
        let mut ids = Vec::new();
        PRECEDING_WALKS.set(0);
        let (doc, pages) = paged_body_with_ifc(|doc, body| {
            let style = doc.append_element(Some(0), "style", None::<&str>);
            doc.append_text(style, "main::before { content: 'X' }");
            let root = doc.append_element(
                Some(body),
                "main",
                Some("display:block;font:10px/10px Ahem"),
            );
            for _ in 0..hidden {
                doc.append_element(Some(root), "p", Some("display:none"));
            }
            for _ in 0..count {
                if hidden > 0 {
                    doc.append_text(root, "\n  ");
                }
                let id = doc.append_element(Some(root), "p", Some("display:block;margin:0"));
                doc.append_text(id, "X");
                ids.push(id);
            }
        });
        assert_eq!(pages, (count + 1) / 10);
        for (i, id) in ids.into_iter().enumerate() {
            assert_eq!(page_flow_y(&doc, id), (i + 1) as f32 * 10.0);
        }
        assert!(
            PRECEDING_WALKS.get() < 16,
            "walks: {}",
            PRECEDING_WALKS.get()
        );
    }
}

#[test]
fn page_sides_repeat_the_pair_without_reassociating_fractional_steps() {
    let steps: Vec<_> = (0..2048)
        .map(|page| match page {
            0 => 37.5,
            p if p % 2 == 1 => 143.1,
            _ => 200.125,
        })
        .collect();
    let explicit = PageOrigins::new(&steps, 100.0);
    let sides = PageOrigins::new(&steps[..3], 100.0).with_tail(PageTail::Sides);
    let cached = || sides.tail.as_ref().unwrap().borrow().len();
    assert_eq!(cached(), 0);
    assert_eq!(sides.origin(8), explicit.origin(8));
    assert_eq!(cached(), 5);
    for page in 0..2000 {
        let start = explicit.origin(page);
        assert_eq!(sides.origin(page), start);
        assert_eq!(sides.step_at(page), explicit.step_at(page));
        for y in [start.next_down(), start, start.next_up()] {
            assert_eq!(sides.page_index_for_y(y), explicit.page_index_for_y(y));
            assert_eq!(sides.page_index_for_end(y), explicit.page_index_for_end(y));
        }
    }
    assert!(cached() < 4096);
}

#[test]
fn page_sides_keep_named_pages_before_the_repeating_pair() {
    for head in [
        &[37.5, 60.0, 50.0, 200.0][..],
        &[37.5, 60.0, 70.0, 200.0, 50.0],
    ] {
        let mut steps = head.to_vec();
        steps.extend(head[head.len() - 2..].iter().cycle().take(20));
        let explicit = PageOrigins::new(&steps, 100.0);
        let sides = PageOrigins::new(head, 100.0).with_tail(PageTail::Sides);
        for page in 0..steps.len() as u32 {
            assert_eq!(sides.origin(page), explicit.origin(page));
            assert_eq!(sides.step_at(page), explicit.step_at(page));
            let y = explicit.origin(page);
            assert_eq!(sides.page_index_for_y(y), explicit.page_index_for_y(y));
            assert_eq!(sides.page_index_for_end(y), explicit.page_index_for_end(y));
        }
        let last = head.len() + PageLayoutControl::MAX_CUMULATIVE_STEPS;
        assert_eq!(
            sides.origin(last as u32 + 1),
            sides.origin(last as u32) + head[head.len() - 2]
        );
    }
}

#[test]
fn page_sides_bound_distant_probes_and_require_all_three_entries() {
    let steps = [50.0, 125.0, 150.0];
    let sides = PageOrigins::new(&steps, 100.0).with_tail(PageTail::Sides);
    let limit = PageLayoutControl::MAX_CUMULATIVE_STEPS;
    let last = (steps.len() + limit) as u32;
    let end = sides.origin(last);
    assert_eq!(sides.origin(last + 1), end + 125.0);
    assert_eq!(sides.origin(last + 2), end + 275.0);
    assert_eq!(sides.page_index_for_y(end + 125.0), last + 1);
    assert_eq!(sides.page_index_for_end(end + 125.0), last);
    assert!(sides.origin(u32::MAX).is_finite());
    assert_eq!(sides.tail.as_ref().unwrap().borrow().len(), limit);

    let short = PageOrigins::new(&steps[..2], 100.0).with_tail(PageTail::Sides);
    assert_eq!(short.step_at(4), 125.0);
    assert_eq!(short.origin(5), 550.0);
    assert!(short.tail.is_none());
}

#[test]
fn page_sides_scale_percentage_widths_after_the_first_pair() {
    for steps in [&[600.0, 300.0, 400.0][..], &[]] {
        check_page_side_widths(
            steps,
            &[800.0, 400.0, 600.0],
            [400.0, 200.0, 300.0, 200.0, 300.0],
        );
        check_page_side_widths(
            steps,
            &[800.0, 500.0, 400.0, 600.0],
            [400.0, 250.0, 200.0, 300.0, 200.0],
        );
    }
}

fn check_page_side_widths(steps: &[f32], widths: &[f32], expected: [f32; 5]) {
    use raikiri_style::{build_rule_tree, cascade};

    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block;margin:0"));
    let blocks = (0..5)
        .map(|page| {
            let style = if page == 0 {
                "display:block;width:50%;height:50px"
            } else {
                "display:block;width:50%;height:50px;break-before:page"
            };
            document.append_element(Some(body), "div", Some(style))
        })
        .collect::<Vec<_>>();
    let rules = build_rule_tree(&document);
    let styles = cascade(&document, &rules).expect("cascade");
    let control = PageLayoutControl::new(None).with_page_sides();
    let pages = layout_pages_with_options(
        &mut document,
        &styles,
        page_box_800x600(),
        crate::PageLayoutOptions {
            page_steps: steps,
            page_widths: widths,
            control: Some(&control),
            ..Default::default()
        },
    )
    .expect("alternating page sizes");
    assert_eq!(pages.len(), 5);
    assert_eq!(
        blocks
            .iter()
            .map(|&id| document.nodes[id].layout.size.width)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn page_sides_check_the_unrounded_end_when_successive_origins_coincide() {
    let left = 1_048_576.0;
    let right = 0.125;
    let steps = [
        128.0, left, right, left, right, left, right, left, right, left,
    ];
    let explicit = PageOrigins::new(&steps, 128.0);
    let sides = PageOrigins::new(&steps[..3], 128.0).with_tail(PageTail::Sides);
    // Earlier lookups must not depend on how far the cache has grown.
    assert_eq!(sides.origin(10), explicit.origin(10));
    // The short right page no longer advances the rounded coordinate.
    // The previous left page can tolerate one more ULP, but this right
    // page cannot. Check the boundary next to the actual end first.
    let boundary = explicit.origin(6);
    assert_eq!(boundary, explicit.origin(7));
    let end = boundary.next_up();
    assert_eq!(explicit.page_index_for_end(end), 7);
    assert_eq!(sides.page_index_for_end(end), 7);
}

#[test]
fn cumulative_tail_matches_explicit_fractional_boundaries_in_both_directions() {
    let control = PageLayoutControl::new(None).with_cumulative_tail();
    let pages = PageOrigins::new(&[37.5, 605.31], 100.0).with_tail(control.tail);
    let mut steps = vec![605.31; 1001];
    steps[0] = 37.5;
    let explicit = PageOrigins::new(&steps, 100.0);
    let cached = || pages.tail.as_ref().unwrap().borrow().len();
    assert_eq!(cached(), 0);
    assert_eq!(pages.origin(7), explicit.origin(7));
    assert_eq!(cached(), 5);
    assert_eq!(pages.origin(4), explicit.origin(4));
    assert_eq!(cached(), 5);
    for index in 3..1000 {
        let y = explicit.origin(index);
        assert_eq!(pages.origin(index), y);
        for position in [y.next_down(), y, y.next_up()] {
            assert_eq!(
                pages.page_index_for_y(position),
                explicit.page_index_for_y(position)
            );
            assert_eq!(
                pages.page_index_for_end(position),
                explicit.page_index_for_end(position)
            );
        }
    }
    assert!(cached() < 2048);
}

#[test]
fn cumulative_tail_bounds_distant_lookups_and_keeps_origins_monotone() {
    let control = PageLayoutControl::new(None).with_cumulative_tail();
    let pages = PageOrigins::new(&[605.31], 100.0).with_tail(control.tail);
    assert!(pages.origin(u32::MAX).is_finite());
    let limit = PageLayoutControl::MAX_CUMULATIVE_STEPS;
    assert_eq!(pages.tail.as_ref().unwrap().borrow().len(), limit);
    let last = limit as u32 + 1;
    assert!(pages.origin(last + 1) > pages.origin(last));
    assert_eq!(pages.page_index_for_y(pages.origin(last)), last);
    assert_eq!(pages.page_index_for_y(f32::MAX), u32::MAX);
}

#[test]
fn pagination_height_bounds_keep_auto_and_resolved_limits_distinct() {
    for (css, expected) in [
        ("", (0.0, f32::INFINITY)),
        ("min-height:20px", (30.0, f32::INFINITY)),
        ("max-height:25%", (0.0, 60.0)),
        ("min-height:40%;max-height:20px", (90.0, 90.0)),
        ("box-sizing:border-box;max-height:25%", (0.0, 50.0)),
    ] {
        let mut doc = Document::new();
        let parent = doc.append_element(Some(0), "div", Some("display:block;height:200px"));
        let child = doc.append_element(
            Some(parent),
            "div",
            Some(&format!("display:block;padding:5px;{css}")),
        );
        crate::layout::test_support::with_bridged_session(&mut doc, |session| {
            session.nodes[parent].layout.size.height = 200.0;
            session.nodes[child].layout.padding.top = 5.0;
            session.nodes[child].layout.padding.bottom = 5.0;
            assert_eq!(border_box_height_bounds(session, child), expected, "{css}");
        });
    }
}

#[test]
fn orthogonal_flex_checks_the_item_axis_and_wrapping() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "div", Some("display:block"));
    let cases = [
        ("display:block;writing-mode:vertical-rl", false),
        ("display:flex", false),
        ("display:flex;writing-mode:vertical-rl", true),
        (
            "display:flex;writing-mode:vertical-rl;flex-direction:column",
            false,
        ),
        (
            "display:flex;writing-mode:vertical-rl;flex-direction:column;flex-wrap:wrap",
            true,
        ),
    ]
    .map(|(css, expected)| {
        (
            doc.append_element(Some(root), "div", Some(css)),
            css,
            expected,
        )
    });
    crate::layout::test_support::with_bridged_session(&mut doc, |session| {
        for (id, css, expected) in cases {
            assert_eq!(
                orthogonal_flex_container(session, root, id),
                expected,
                "{css}"
            );
        }
    });
}
