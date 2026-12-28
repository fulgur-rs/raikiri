use super::*;
use raikiri_style::ComputedLengthPercentageOrAuto;
use std::cell::Cell;

fn fixture(
    widths: &[u8],
    collapse_middle: bool,
) -> (Document, raikiri_style::CascadeResult, usize, Vec<usize>) {
    let mut doc = Document::new();
    let table = append_grid_part(
        &mut doc,
        0,
        "table",
        DisplayValue::Table,
        "display:table;border-collapse:collapse",
    );
    let row = append_grid_part(
        &mut doc,
        table,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    let cells = widths
        .iter()
        .map(|width| {
            append_grid_part(
                &mut doc,
                row,
                "td",
                DisplayValue::TableCell,
                &format!("display:table-cell;width:20px;height:10px;border:{width}px solid black"),
            )
        })
        .collect();
    if collapse_middle {
        for index in 0..widths.len() {
            append_grid_part(
                &mut doc,
                table,
                "col",
                DisplayValue::TableColumn,
                if index == 1 {
                    "display:table-column;visibility:collapse"
                } else {
                    "display:table-column"
                },
            );
        }
    }
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &cascade).unwrap();
    (doc, cascade, table, cells)
}

thread_local! {
    static FIRST_CELL: Cell<Option<usize>> = const { Cell::new(None) };
    static WIDTH_FAILURE_AFTER: Cell<usize> = const { Cell::new(2) };
    static PAINT_FAILURE_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
    static SAW_IN_PLACE: Cell<bool> = const { Cell::new(false) };
}

#[test]
fn border_scope_table_restores_width_and_commits_paint() {
    fn inspect(tree: &mut LayoutSession<'_>, idx: usize) {
        if FIRST_CELL.get() == Some(idx) {
            assert_eq!(
                tree.table_style(idx).border().right,
                LengthPercentage::length(4.5)
            );
            assert_eq!(
                tree.style_view(idx).border().right,
                LengthPercentage::length(4.5)
            );
        }
    }
    for views in [false, true] {
        let (mut doc, cascade, table, cells) = fixture(&[2, 9], false);
        let first = cells[0];
        let authored = border_in_document(&mut doc, first);
        let mut tree = if views {
            LayoutSession::with_cascade(&mut doc, &cascade)
        } else {
            LayoutSession::bridged(&mut doc, &cascade)
        };
        if views {
            crate::layout::style_views::tests::prepare_all_layout_views(&mut tree);
            assert!(!tree.layout_dirty);
        }
        FIRST_CELL.set(Some(first));
        super::cell_scope_tests::with_inspector(inspect, || {
            super::super::compute_table_layout_checked(
                &mut tree,
                table.into(),
                column_probe_input(),
            )
        })
        .unwrap();
        FIRST_CELL.set(None);
        assert_eq!(tree.table_style(first).border(), authored);
        assert_eq!(
            tree.nodes[first]
                .collapsed_border
                .unwrap()
                .right
                .width()
                .px(),
            9.0
        );
        assert_eq!(tree.override_checkpoint(), 0);
    }
}

#[test]
fn border_scope_in_place_panic_restores_remaining() {
    fn fail(tree: &mut LayoutSession<'_>, idx: usize) {
        if FIRST_CELL.get() == Some(idx) {
            assert_eq!(
                tree.table_style(idx).border().right,
                LengthPercentage::length(4.5)
            );
            assert_eq!(
                tree.nodes[idx].collapsed_border.unwrap().right.width().px(),
                9.0
            );
            SAW_IN_PLACE.set(true);
            panic!("in-place descendant failure");
        }
    }
    let (mut doc, _, table, cells) = fixture(&[2, 9, 3], true);
    let first = cells[0];
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    // Bridging clears the paint, so the earlier paint is set once it is done.
    tree.nodes[first].collapsed_border = Some(Sides {
        right: collapsed_candidate(BorderStyle::Solid, 3.0, CssColor::BLACK).border,
        ..Sides::all(collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK).border)
    });
    let mut grid = super::super::cache::table_grid(&mut tree, table).unwrap();
    let prepared =
        super::super::cache::prepared_borders(&mut tree, table, &grid, None, Edges::ZERO);
    let columns = prepared.columns_in_place.as_ref().unwrap();
    let entries = columns.remaining.entries(&tree);
    FIRST_CELL.set(Some(first));
    SAW_IN_PLACE.set(false);
    tree.with_overrides(entries, |tree| {
        let checkpoint = tree.override_checkpoint();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::cell_scope_tests::with_inspector(fail, || {
                super::super::measured_in_place(tree, Some(columns), |tree| {
                    super::super::resolve_row_heights(
                        tree,
                        &mut grid,
                        &[30.0, 30.0, 30.0],
                        (0.0, 0.0),
                        None,
                    )
                })
            })
        }))
        .unwrap_err();
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"in-place descendant failure")
        );
        assert!(SAW_IN_PLACE.get());
        // The borders resolve over the whole grid, so the line the first cell
        // shares with the collapsed one stays 9px and the cell keeps its 4.5px
        // inner half; the paint set before the scope is back.
        assert_eq!(
            tree.table_style(first).border().right,
            LengthPercentage::length(4.5)
        );
        assert_eq!(
            tree.nodes[first]
                .collapsed_border
                .unwrap()
                .right
                .width()
                .px(),
            3.0
        );
        assert_eq!(tree.override_checkpoint(), checkpoint);
    });
    FIRST_CELL.set(None);
}

pub(in crate::layout::table) fn after_paint_entry(
    _tree: &LayoutSession<'_>,
    _idx: usize,
    count: usize,
) {
    if PAINT_FAILURE_AFTER.get() == Some(count) {
        panic!("paint setup failure");
    }
}

fn prepared_state(
    tree: &mut LayoutSession<'_>,
    table: usize,
) -> std::rc::Rc<super::super::cache::PreparedBorders> {
    let grid = super::super::cache::table_grid(tree, table).unwrap();
    super::super::cache::prepared_borders(tree, table, &grid, None, Edges::ZERO)
}

#[test]
fn border_scope_setup_failure_rolls_back_width_and_paint() {
    fn width_failure(_tree: &LayoutSession<'_>, _idx: usize, count: usize) {
        if count == WIDTH_FAILURE_AFTER.get() {
            panic!("width setup failure");
        }
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PAINT_FAILURE_AFTER.set(None);
        }
    }
    for (paint, count) in [(false, 2), (false, 5), (true, 1), (true, 3)] {
        let (mut doc, _, table, cells) = fixture(&[2, 9], false);
        let row = doc.nodes[cells[0]].parent.unwrap();
        let row_paint = doc.nodes[row].collapsed_border;
        let originals: Vec<_> = cells
            .iter()
            .map(|&idx| {
                (
                    idx,
                    border_in_document(&mut doc, idx),
                    doc.nodes[idx].collapsed_border,
                )
            })
            .collect();
        let session_cascade = crate::layout::test_support::cascaded(&doc);
        let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
        let prepared = prepared_state(&mut tree, table);
        let state = prepared.borders.as_ref().unwrap();
        let _reset = Reset;
        WIDTH_FAILURE_AFTER.set(count);
        if paint {
            PAINT_FAILURE_AFTER.set(Some(count));
        }
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut run = || {
                super::super::border_scopes::with_table_borders(
                    &mut tree,
                    state,
                    |_| -> Result<(), ()> { panic!("unreachable body") },
                )
            };
            if paint {
                run()
            } else {
                crate::layout::style_views::tests::with_setup_inspector(width_failure, run)
            }
        }))
        .unwrap_err();
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&if paint {
                "paint setup failure"
            } else {
                "width setup failure"
            })
        );
        assert_eq!(tree.override_checkpoint(), 0);
        for (idx, border, painted) in originals {
            assert_eq!(tree.table_style(idx).border(), border);
            assert_eq!(tree.nodes[idx].collapsed_border, painted);
        }
        assert_eq!(tree.nodes[row].collapsed_border, row_paint);
    }
}

#[test]
fn border_scope_outer_error_keeps_successful_nested_paint() {
    for panic_body in [false, true] {
        let (mut doc, _, outer, cells) = fixture(&[2, 9], false);
        let nested = append_grid_part(
            &mut doc,
            cells[0],
            "table",
            DisplayValue::Table,
            "display:table;border-collapse:collapse",
        );
        let row = append_grid_part(
            &mut doc,
            nested,
            "tr",
            DisplayValue::TableRow,
            "display:table-row",
        );
        let mut nested_cells = Vec::new();
        for width in [3, 7] {
            nested_cells.push(append_grid_part(
                &mut doc,
                row,
                "td",
                DisplayValue::TableCell,
                &format!("display:table-cell;width:10px;border:{width}px solid black"),
            ));
        }
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
        let session_cascade = crate::layout::test_support::cascaded(&doc);
        let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
        let prepared = prepared_state(&mut tree, outer);
        let state = prepared.borders.as_ref().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::super::border_scopes::with_table_borders(
                &mut tree,
                state,
                |tree| -> Result<(), ()> {
                    super::super::compute_table_layout_checked(
                        tree,
                        nested.into(),
                        column_probe_input(),
                    )
                    .unwrap();
                    tree.record_pass_override(
                        cells[0],
                        margin_left_override(ComputedLengthPercentageOrAuto::Px(91.0)),
                    );
                    if panic_body {
                        panic!("outer table failure");
                    }
                    Err(())
                },
            )
        }));
        if panic_body {
            assert_eq!(
                result.unwrap_err().downcast_ref::<&str>(),
                Some(&"outer table failure")
            );
        } else {
            assert_eq!(result.unwrap(), Err(()));
        }
        assert_eq!(tree.nodes[cells[0]].collapsed_border, None);
        assert_eq!(
            tree.table_style(cells[0]).border().right,
            LengthPercentage::length(2.0)
        );
        assert_eq!(
            tree.table_style(cells[0]).margin().left,
            LengthPercentageAuto::length(91.0)
        );
        assert_eq!(
            tree.nodes[nested_cells[0]]
                .collapsed_border
                .unwrap()
                .right
                .width()
                .px(),
            7.0
        );
        assert_eq!(tree.override_checkpoint(), 0);
    }
}

#[test]
fn border_scope_temporary_reset_is_explicit_and_restores_outer_values() {
    use super::super::{
        CellBorderSide,
        border_scopes::{with_table_borders, with_temporary_borders},
    };
    let (mut doc, _, table, cells) = fixture(&[2, 9], false);
    let first = cells[0];
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let grid = super::super::cache::table_grid(&mut tree, table).unwrap();
    let authored =
        super::super::BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    let mut outer = authored.clone();
    let mut used = authored.clone();
    let outer_winner = collapsed_candidate(BorderStyle::Solid, 17.0, CssColor::BLACK);
    let inner_winner = collapsed_candidate(BorderStyle::Double, 9.0, CssColor::BLACK);
    outer.set_side(
        first,
        CellBorderSide::Right,
        outer_winner.border,
        outer_winner.taffy_width,
    );
    used.set_side(
        first,
        CellBorderSide::Right,
        inner_winner.border,
        inner_winner.taffy_width,
    );
    let result: Result<(), ()> = with_table_borders(&mut tree, &outer, |tree| {
        assert_eq!(
            tree.table_style(first).border().right,
            LengthPercentage::length(17.0)
        );
        with_temporary_borders(tree, &authored, |tree| {
            assert_eq!(
                tree.table_style(first).border().right,
                LengthPercentage::length(2.0)
            );
            assert_eq!(tree.nodes[first].collapsed_border, None);
            let result: Result<(), ()> = with_temporary_borders(tree, &used, |tree| {
                assert_eq!(
                    tree.table_style(first).border().right,
                    LengthPercentage::length(9.0)
                );
                assert_eq!(
                    tree.nodes[first]
                        .collapsed_border
                        .unwrap()
                        .right
                        .width()
                        .px(),
                    9.0
                );
                tree.record_pass_override(
                    first,
                    margin_left_override(ComputedLengthPercentageOrAuto::Px(91.0)),
                );
                Err(())
            });
            assert_eq!(result, Err(()));
            assert_eq!(
                tree.table_style(first).border().right,
                LengthPercentage::length(2.0)
            );
            assert_eq!(tree.nodes[first].collapsed_border, None);
        });
        assert_eq!(
            tree.table_style(first).border().right,
            LengthPercentage::length(17.0)
        );
        assert_eq!(
            tree.nodes[first]
                .collapsed_border
                .unwrap()
                .right
                .width()
                .px(),
            17.0
        );
        Err(())
    });
    assert_eq!(result, Err(()));
    assert_eq!(
        tree.table_style(first).border().right,
        LengthPercentage::length(2.0)
    );
    assert_eq!(tree.nodes[first].collapsed_border, None);
    assert_eq!(
        tree.table_style(first).margin().left,
        LengthPercentageAuto::length(91.0)
    );
    assert_eq!(tree.override_checkpoint(), 0);
}

#[test]
fn border_scope_native_panic_restores_original_paint() {
    fn fail(tree: &mut LayoutSession<'_>, idx: usize) {
        if FIRST_CELL.get() == Some(idx) {
            assert_eq!(
                tree.table_style(idx).border().right,
                LengthPercentage::length(4.5)
            );
            panic!("native table failure");
        }
    }
    let (mut doc, _, table, cells) = fixture(&[2, 9, 3], true);
    let originals: Vec<_> = cells
        .iter()
        .map(|&idx| {
            (
                idx,
                border_in_document(&mut doc, idx),
                doc.nodes[idx].collapsed_border,
            )
        })
        .collect();
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    FIRST_CELL.set(Some(cells[0]));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::cell_scope_tests::with_inspector(fail, || {
            super::super::compute_table_layout_checked(
                &mut tree,
                table.into(),
                column_probe_input(),
            )
        })
    }))
    .unwrap_err();
    FIRST_CELL.set(None);
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"native table failure"));
    for (idx, border, paint) in originals {
        assert_eq!(tree.table_style(idx).border(), border);
        assert_eq!(tree.nodes[idx].collapsed_border, paint);
    }
    assert_eq!(tree.override_checkpoint(), 0);
    let output =
        super::super::compute_table_layout_checked(&mut tree, table.into(), column_probe_input())
            .unwrap();
    assert!(output.size.width > 0.0);
    assert_eq!(
        tree.nodes[cells[0]]
            .collapsed_border
            .unwrap()
            .right
            .width()
            .px(),
        9.0
    );
}

#[test]
fn border_scope_nested_cold_table_keeps_publication() {
    use super::super::border_scopes::with_table_borders;
    let (mut doc, _, outer, cells) = fixture(&[2, 9], false);
    let nested = append_grid_part(
        &mut doc,
        cells[0],
        "table",
        DisplayValue::Table,
        "display:table;border-collapse:collapse",
    );
    let row = append_grid_part(
        &mut doc,
        nested,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    doc.append_element(
        Some(row),
        "div",
        Some("display:block;width:20px;height:10px"),
    );
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
    let mut tree = LayoutSession::with_cascade(&mut doc, &computed);
    tree.prepare_style_views();
    tree.sync_layout_cache_mutations();
    assert!(!tree.layout_dirty);
    assert!(tree.box_style_data.is_ready());
    let synthetic = tree
        .nodes
        .layout_keys()
        .find(|&idx| {
            matches!(
                tree.nodes.box_key(idx),
                Some(crate::node::arena::BoxKey::AnonymousCell(_))
            )
        })
        .expect("orphan child has a prepared synthetic cell");
    let prepared = prepared_state(&mut tree, outer);
    let publication = tree.layout_cache_context.publication_epoch();
    let foundation = tree.box_style_data.stamp();
    super::super::GRID_BUILDS.set(0);
    super::super::BORDER_RESOLUTIONS.set(0);
    with_table_borders(
        &mut tree,
        prepared.borders.as_ref().unwrap(),
        |tree| -> Result<(), ()> {
            let first = super::super::compute_table_layout_checked(
                tree,
                nested.into(),
                column_probe_input(),
            )
            .unwrap();
            let paint = tree.nodes[synthetic].collapsed_border;
            assert!(paint.is_some());
            let second = super::super::compute_table_layout_checked(
                tree,
                nested.into(),
                column_probe_input(),
            )
            .unwrap();
            assert_eq!(first.size, second.size);
            assert_eq!(tree.nodes[synthetic].collapsed_border, paint);
            assert!(first.size.width > 0.0);
            assert!(!tree.layout_dirty);
            assert!(tree.box_style_data.is_ready());
            assert_eq!(tree.layout_cache_context.publication_epoch(), publication);
            assert_eq!(tree.box_style_data.stamp(), foundation);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(super::super::GRID_BUILDS.get(), 1);
    assert_eq!(super::super::BORDER_RESOLUTIONS.get(), 1);
    assert_eq!(tree.layout_cache_context.publication_epoch(), publication);
    assert_eq!(tree.box_style_data.stamp(), foundation);
    assert_eq!(tree.override_checkpoint(), 0);
}

#[test]
fn border_scope_publications_keep_linear_entries_and_no_history() {
    fn count(_tree: &LayoutSession<'_>, _idx: usize, count: usize) {
        MAX_WIDTH_ENTRIES.set(MAX_WIDTH_ENTRIES.get().max(count));
    }
    thread_local! { static MAX_WIDTH_ENTRIES: Cell<usize> = const { Cell::new(0) }; }
    for (rows, columns) in [(2, 2), (32, 16), (64, 16)] {
        let (mut doc, table, first) = super::cache_tests::fixture(rows, columns);
        let authored = border_in_document(&mut doc, first);
        let session_cascade = crate::layout::test_support::cascaded(&doc);
        let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
        let prepared = prepared_state(&mut tree, table);
        let state = prepared.borders.as_ref().unwrap();
        assert_eq!(state.entries(&tree).len(), 4 * rows * columns);
        MAX_WIDTH_ENTRIES.set(0);
        for _ in 0..3 {
            crate::layout::style_views::tests::with_setup_inspector(count, || {
                super::super::border_scopes::with_table_borders(
                    &mut tree,
                    state,
                    |tree| -> Result<(), ()> {
                        assert_eq!(tree.override_checkpoint(), 4 * rows * columns);
                        Ok(())
                    },
                )
            })
            .unwrap();
            assert_eq!(tree.override_checkpoint(), 0);
            assert_eq!(tree.table_style(first).border(), authored);
        }
        assert_eq!(MAX_WIDTH_ENTRIES.get(), 4 * rows * columns);
        eprintln!(
            "{rows}x{columns}: {} entries per publication, no retained history",
            MAX_WIDTH_ENTRIES.get()
        );
    }
}

#[test]
fn border_scope_cache_hit_and_forced_miss_keep_geometry_and_paint() {
    for collapsed in [false, true] {
        let (mut doc, _, table, cells) = fixture(&[2, 9, 3], collapsed);
        let session_cascade = crate::layout::test_support::cascaded(&doc);
        let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
        tree.sync_layout_cache_mutations();
        let publication = tree.layout_cache_context.publication_epoch();
        super::super::GRID_BUILDS.set(0);
        super::super::BORDER_RESOLUTIONS.set(0);
        let input = column_probe_input();
        let first =
            super::super::compute_table_layout_checked(&mut tree, table.into(), input).unwrap();
        let expected: Vec<_> = cells
            .iter()
            .map(|&idx| {
                (
                    tree.table_style(idx).border(),
                    tree.nodes[idx].collapsed_border,
                    tree.nodes[idx].layout,
                )
            })
            .collect();
        let resolutions = super::super::BORDER_RESOLUTIONS.get();
        assert!(resolutions > 0);
        for force in [false, true] {
            if force {
                tree.context.table_cache.clear();
            }
            let repeated =
                super::super::compute_table_layout_checked(&mut tree, table.into(), input).unwrap();
            assert_eq!(repeated.size, first.size);
            let actual: Vec<_> = cells
                .iter()
                .map(|&idx| {
                    (
                        tree.table_style(idx).border(),
                        tree.nodes[idx].collapsed_border,
                        tree.nodes[idx].layout,
                    )
                })
                .collect();
            assert_eq!(actual, expected);
            assert_eq!(super::super::GRID_BUILDS.get(), if force { 2 } else { 1 });
            assert_eq!(
                super::super::BORDER_RESOLUTIONS.get(),
                resolutions * if force { 2 } else { 1 }
            );
            assert_eq!(tree.layout_cache_context.publication_epoch(), publication);
            assert_eq!(tree.override_checkpoint(), 0);
        }
    }
}

#[test]
fn border_scope_empty_table_keeps_natural_and_assigned_widths() {
    for (parent_display, parent_css, assigned) in [
        (DisplayValue::Block, "display:block", false),
        (DisplayValue::Flex, "display:flex", true),
        (DisplayValue::Grid, "display:grid", true),
    ] {
        for collapse in [false, true] {
            for known in [None, Some(8.0), Some(80.0)] {
                let mut doc = Document::new();
                let parent = append_grid_part(&mut doc, 0, "div", parent_display, parent_css);
                let table = append_grid_part(
                    &mut doc,
                    parent,
                    "table",
                    DisplayValue::Table,
                    if collapse {
                        "display:table;border-collapse:collapse;padding:5px;border:2px solid black"
                    } else {
                        "display:table;padding:5px;border:2px solid black"
                    },
                );
                doc.mark_in_document_flags();
                let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
                crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
                let session_cascade = crate::layout::test_support::cascaded(&doc);
                let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
                let mut input = column_probe_input();
                input.known_dimensions.width = known;
                let output =
                    super::super::compute_table_layout_checked(&mut tree, table.into(), input)
                        .unwrap();
                // The collapsing model drops the table's padding (CSS 2.1
                // section 17.6.2), leaving only its border.
                let natural = if collapse { 4.0_f32 } else { 14.0 };
                let expected = match (assigned, known) {
                    (true, Some(width)) => width,
                    (false, Some(width)) => natural.min(width),
                    (_, None) => natural,
                };
                assert_eq!(output.size.width, expected);
                assert_eq!(tree.override_checkpoint(), 0);
            }
        }
    }
}

#[test]
fn uncentered_borders_clear_junction_heights_but_keep_corner_owners() {
    use super::super::border_scopes::with_temporary_borders;
    use crate::paint_rules::{CollapsedCorners, CornerOwner};

    let (mut doc, cascade, table, cells) = fixture(&[2], false);
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let grid = super::super::cache::table_grid(&mut tree, table).unwrap();
    let mut state =
        super::super::BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    let cell = cells[0];
    let corners = CollapsedCorners {
        top_left: CornerOwner::Vertical,
        junction_heights: [2.0, 4.0, 6.0, 8.0],
        ..Default::default()
    };
    state.set_corners(cell, corners);
    with_temporary_borders(&mut tree, &state, |tree| {
        assert_eq!(
            tree.nodes[cell].collapsed_corners,
            Some(CollapsedCorners {
                junction_heights: [0.0; 4],
                ..corners
            })
        );
    });
}

#[test]
fn centered_border_flags_follow_temporary_scopes_and_unwind() {
    use super::super::border_scopes::{with_table_borders, with_temporary_borders};
    for panic_body in [false, true] {
        let (mut doc, _, table, cells) = fixture(&[2], false);
        let cascade = crate::layout::test_support::cascaded(&doc);
        let mut tree = LayoutSession::bridged(&mut doc, &cascade);
        let grid = super::super::cache::table_grid(&mut tree, table).unwrap();
        let authored = super::super::BorderState::authored(
            &tree,
            &grid,
            super::super::BorderFrame::physical(),
        );
        let prepared = prepared_state(&mut tree, table);
        let state = prepared.borders.as_ref().unwrap();
        let cell = cells[0];
        assert!(!tree.nodes[cell].centered_collapsed_borders());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_table_borders(&mut tree, state, |tree| -> Result<(), ()> {
                assert!(tree.nodes[cell].centered_collapsed_borders());
                with_temporary_borders(tree, &authored, |tree| {
                    assert!(!tree.nodes[cell].centered_collapsed_borders());
                });
                assert!(tree.nodes[cell].centered_collapsed_borders());
                if panic_body {
                    panic!("centered border scope");
                }
                Err(())
            })
        }));
        if panic_body {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap(), Err(()));
        }
        assert!(!tree.nodes[cell].centered_collapsed_borders());
        assert_eq!(tree.override_checkpoint(), 0);
    }
}

#[test]
fn a_new_layout_clears_centered_flags_for_separate_tables() {
    let (mut doc, _, table, cells) = fixture(&[2], false);
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.attach_child(body, table);
    for (css, centered) in [
        ("display:table;border-collapse:collapse", true),
        ("display:table;border-collapse:separate", false),
        (
            "display:table;border-collapse:collapse;writing-mode:vertical-rl",
            true,
        ),
        ("display:table;border-collapse:collapse", true),
    ] {
        doc.set_element_attribute(table, "style", css).unwrap();
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
        assert_eq!(doc.nodes[cells[0]].centered_collapsed_borders(), centered);
    }
}

#[test]
fn asymmetric_used_table_edges_are_stored_on_physical_axes() {
    for mode in ["vertical-rl", "vertical-lr"] {
        for display in ["grid", "flex;flex-direction:column"] {
            let mut doc = Document::new();
            let html = doc.append_element(Some(0), "html", Some("display:block"));
            let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
            let parent = doc.append_element(
                Some(body),
                "div",
                Some(&format!(
                    "display:{display};writing-mode:{mode};width:100px;height:100px"
                )),
            );
            let table = doc.append_element(Some(parent),"table",Some("display:table;writing-mode:horizontal-tb;border-collapse:collapse;border-top:2px solid;border-bottom:6px solid"));
            for (height, visibility) in [(40, "collapse"), (20, "visible")] {
                let row = doc.append_element(
                    Some(table),
                    "tr",
                    Some(&format!("display:table-row;visibility:{visibility}")),
                );
                doc.append_element(
                    Some(row),
                    "td",
                    Some(&format!(
                        "display:table-cell;height:{height}px;padding:0;border:2px solid"
                    )),
                );
            }
            doc.mark_in_document_flags();
            let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
            crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
            assert_eq!(doc.nodes[table].layout.border.top, 1.0);
            assert_eq!(doc.nodes[table].layout.border.bottom, 3.0);
        }
    }
}

/// Two cells in a collapsed table of the `direction`, with the `left` and
/// `right` border widths `a` and `b` state.
fn collapsed_pair(
    direction: &str,
    a: (u8, u8),
    b: (u8, u8),
) -> (Document, raikiri_style::CascadeResult, usize, [usize; 2]) {
    let mut doc = Document::new();
    let table = append_grid_part(
        &mut doc,
        0,
        "table",
        DisplayValue::Table,
        &format!("display:table;border-collapse:collapse;direction:{direction}"),
    );
    let row = append_grid_part(
        &mut doc,
        table,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    let cell = |doc: &mut Document, (left, right): (u8, u8)| {
        append_grid_part(
            doc,
            row,
            "td",
            DisplayValue::TableCell,
            &format!(
                "display:table-cell;width:20px;height:10px;\
                 border-left:{left}px solid black;border-right:{right}px solid black"
            ),
        )
    };
    let cells = [cell(&mut doc, a), cell(&mut doc, b)];
    doc.mark_in_document_flags();
    let cascade = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &cascade).unwrap();
    (doc, cascade, table, cells)
}

/// The left and right border widths painted on the cells of the table once it
/// is laid out.
fn painted_sides(direction: &str, a: (u8, u8), b: (u8, u8)) -> [(f32, f32); 2] {
    let (mut doc, cascade, table, cells) = collapsed_pair(direction, a, b);
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    super::super::compute_table_layout_checked(&mut tree, table.into(), column_probe_input())
        .unwrap();
    cells.map(|cell| {
        let paint = tree.nodes[cell].collapsed_border.expect("collapsed paint");
        (paint.left.width().px(), paint.right.width().px())
    })
}

#[test]
fn rtl_table_paints_the_collapsed_winners_on_the_physical_sides() {
    // The first column is on the right, so the border between the cells is the
    // right border of `b` against the left border of `a`, and the table edges
    // are the left of `b` and the right of `a`.
    let rtl = painted_sides("rtl", (6, 2), (4, 8));
    assert_eq!(rtl, [(8.0, 2.0), (4.0, 8.0)]);
    // The same borders in `ltr` put `a` on the left: the border between the
    // cells is the right of `a` against the left of `b`, and `b` wins it.
    let ltr = painted_sides("ltr", (6, 2), (4, 8));
    assert_eq!(ltr, [(6.0, 4.0), (4.0, 8.0)]);
    // The mirror image of the `rtl` table, `a` and `b` swapped and every border
    // turned around, paints the mirror image of what the `rtl` table paints.
    let mirrored = painted_sides("ltr", (2, 6), (8, 4));
    assert_eq!(mirrored, [(2.0, 8.0), (8.0, 4.0)]);
}

#[test]
fn prepared_borders_key_on_the_merged_columns() {
    // A size probe can change which columns the grid merges away (a fixed
    // table probed at an auto width) without a new epoch, so the prepared
    // borders of one merge mask must not serve another.
    let (mut doc, _, table, _) = fixture(&[2, 9, 3], false);
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let grid = super::super::cache::table_grid(&mut tree, table).unwrap();
    assert_eq!(grid.merged_columns, vec![false; 3]);
    let first = super::super::cache::prepared_borders(&mut tree, table, &grid, None, Edges::ZERO);
    let again = super::super::cache::prepared_borders(&mut tree, table, &grid, None, Edges::ZERO);
    assert!(std::rc::Rc::ptr_eq(&first, &again));
    let kept_all = super::super::TableGrid {
        merged_columns: Vec::new(),
        ..grid.clone()
    };
    let other =
        super::super::cache::prepared_borders(&mut tree, table, &kept_all, None, Edges::ZERO);
    assert!(!std::rc::Rc::ptr_eq(&first, &other));
}

#[test]
fn unchanged_cell_borders_respect_an_enclosing_width_override() {
    use raikiri_layout_style::{LengthProperty, OwnedPropertyOverride};

    let (mut doc, cascade, table, cells) = fixture(&[0, 0, 0], false);
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let prepared = prepared_state(&mut tree, table);
    let state = prepared.borders.as_ref().unwrap();
    assert!(state.entries(&tree).is_empty());

    // One cell's effective edge differs even though its authored border
    // still matches the other cells. The inner scope must restore it.
    let cell = cells[1];
    let key = tree.nodes.box_key(cell).unwrap();
    let outer = OwnedPropertyOverride::length(
        LengthProperty::BorderLeft,
        ComputedLengthPercentageOrAuto::Px(7.0),
        true,
    )
    .unwrap();
    tree.with_overrides(vec![(key, outer)], |tree| {
        let entries = state.entries(tree);
        assert_eq!(entries.len(), 4);
        assert!(entries.iter().all(|(id, _)| *id == key));
        super::super::border_scopes::with_table_borders(tree, state, |tree| -> Result<(), ()> {
            assert_eq!(
                tree.table_style(cell).border().left,
                LengthPercentage::length(0.0)
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(
            tree.table_style(cell).border().left,
            LengthPercentage::length(7.0)
        );
    });
    assert_eq!(tree.override_checkpoint(), 0);
    assert!(state.entries(&tree).is_empty());
}

#[test]
fn unchanged_cell_borders_leave_the_winning_neighbor_in_paint() {
    let (mut doc, cascade, table, cells) = fixture(&[0, 0, 8], false);
    let mut tree = LayoutSession::bridged(&mut doc, &cascade);
    let prepared = prepared_state(&mut tree, table);
    let state = prepared.borders.as_ref().unwrap();
    let first = tree.nodes.box_key(cells[0]).unwrap();
    let entries = state.entries(&tree);
    assert_eq!(entries.len(), 8);
    assert!(entries.iter().all(|(id, _)| *id != first));
    super::super::border_scopes::with_table_borders(&mut tree, state, |tree| -> Result<(), ()> {
        assert_eq!(
            tree.table_style(cells[1]).border().right,
            LengthPercentage::length(4.0)
        );
        assert_eq!(
            tree.table_style(cells[2]).border().left,
            LengthPercentage::length(4.0)
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(
        tree.nodes[cells[1]]
            .collapsed_border
            .unwrap()
            .right
            .width()
            .px(),
        8.0
    );
    assert_eq!(tree.override_checkpoint(), 0);
}
