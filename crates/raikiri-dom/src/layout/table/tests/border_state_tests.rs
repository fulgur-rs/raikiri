use super::super::{CellIndex, TableGrid, border_state::BorderState};
use super::*;

#[test]
fn border_state_resolves_without_document_publication() {
    let mut doc = Document::new();
    let left = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 9.0, CssColor::BLACK),
    );
    let right = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK),
    );
    let grid = TableGrid {
        n_cols: 2,
        rows: vec![0],
        cells: vec![
            make_cell(left, 0, 0, 1, 1, Dimension::auto()),
            make_cell(right, 0, 1, 1, 1, Dimension::auto()),
        ],
        col_widths: Vec::new(),
        merged_columns: Vec::new(),
    };
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let mut state = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    let before_paint = tree.nodes[right].collapsed_border;
    super::super::resolve_collapsed_borders(
        &tree,
        &mut state,
        &grid,
        &CellIndex::new(&grid),
        (0, false),
    );
    assert_eq!(
        state.cell(right).unwrap().widths.left,
        LengthPercentage::length(9.0)
    );
    assert_eq!(
        tree.table_style(right).border().left,
        LengthPercentage::length(2.0)
    );
    assert_eq!(tree.nodes[right].collapsed_border, before_paint);
}

#[test]
fn border_state_authored_ignores_previous_success_and_outer_width() {
    use raikiri_layout_style::{LengthProperty, OwnedPropertyOverride};
    use raikiri_style::ComputedLengthPercentageOrAuto as L;
    let mut doc = Document::new();
    let cell = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK),
    );
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    tree.record_pass_override(
        cell,
        OwnedPropertyOverride::length(LengthProperty::BorderLeft, L::Px(17.0), true).unwrap(),
    );
    tree.nodes[cell].collapsed_border = Some(Sides::all(
        collapsed_candidate(BorderStyle::Double, 17.0, CssColor::BLACK).border,
    ));
    let grid = TableGrid {
        n_cols: 1,
        rows: vec![0],
        cells: vec![make_cell(cell, 0, 0, 1, 1, Dimension::auto())],
        col_widths: Vec::new(),
        merged_columns: Vec::new(),
    };
    let state = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    assert_eq!(
        state.cell(cell).unwrap().widths.left,
        LengthPercentage::length(2.0)
    );
    assert_eq!(state.cell(cell).unwrap().paint, None);
    assert_eq!(
        tree.table_style(cell).border().left,
        LengthPercentage::length(17.0)
    );
    assert!(tree.nodes[cell].collapsed_border.is_some());
}

#[test]
fn border_state_resets_to_authored_not_outer_used() {
    use raikiri_layout_style::{LengthProperty, OwnedPropertyOverride};
    use raikiri_style::ComputedLengthPercentageOrAuto as L;
    let mut doc = Document::new();
    let cell = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK),
    );
    let grid = TableGrid {
        n_cols: 1,
        rows: vec![0],
        cells: vec![make_cell(cell, 0, 0, 1, 1, Dimension::auto())],
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let key = tree.nodes.box_key(cell).unwrap();
    let outer =
        OwnedPropertyOverride::length(LengthProperty::BorderLeft, L::Px(17.0), true).unwrap();
    tree.with_overrides(vec![(key, outer)], |tree| {
        let mut state = BorderState::authored(tree, &grid, super::super::BorderFrame::physical());
        let winner = collapsed_candidate(BorderStyle::Double, 9.0, CssColor::BLACK);
        state.set_side(
            cell,
            super::super::CellBorderSide::Left,
            winner.border,
            winner.taffy_width,
        );
        assert!(state.cell(cell).unwrap().paint.is_some());
        state.reset_authored(tree, &grid);
        assert_eq!(
            state.cell(cell).unwrap().widths.left,
            LengthPercentage::length(2.0)
        );
        assert_eq!(state.cell(cell).unwrap().paint, None);
        tree.with_overrides(state.entries(tree), |tree| {
            assert_eq!(
                tree.table_style(cell).border().left,
                LengthPercentage::length(2.0)
            );
        });
        state.set_side(
            cell,
            super::super::CellBorderSide::Left,
            winner.border,
            winner.taffy_width,
        );
        tree.with_overrides(state.entries(tree), |tree| {
            assert_eq!(
                tree.table_style(cell).border().left,
                LengthPercentage::length(9.0)
            );
        });
        assert_eq!(
            tree.table_style(cell).border().left,
            LengthPercentage::length(17.0)
        );
    });
    assert_eq!(
        tree.table_style(cell).border().left,
        LengthPercentage::length(2.0)
    );
}

#[test]
fn border_state_remaining_keeps_excluded_cells() {
    let mut doc = Document::new();
    let left = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK),
    );
    let right = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 9.0, CssColor::BLACK),
    );
    let grid = TableGrid {
        n_cols: 2,
        rows: vec![0],
        cells: vec![
            make_cell(left, 0, 0, 1, 1, Dimension::auto()),
            make_cell(right, 0, 1, 1, 1, Dimension::auto()),
        ],
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let shown = TableGrid {
        n_cols: 1,
        rows: vec![0],
        cells: vec![make_cell(right, 0, 0, 1, 1, Dimension::auto())],
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let mut state = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    super::super::resolve_collapsed_borders(
        &tree,
        &mut state,
        &grid,
        &CellIndex::new(&grid),
        (0, false),
    );
    let excluded = state.cell(left).unwrap().clone();
    assert_eq!(excluded.widths.right, LengthPercentage::length(9.0));
    state.reset_authored(&tree, &shown);
    super::super::resolve_collapsed_borders(
        &tree,
        &mut state,
        &shown,
        &CellIndex::new(&shown),
        (0, false),
    );
    assert_eq!(state.cell(left).unwrap(), &excluded);
    // The excluded cell still needs its winning edge. The remaining
    // cell already has its resolved widths.
    let entries = state.entries(&tree);
    let key = tree.nodes.box_key(left).unwrap();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().all(|(id, _)| *id == key));
    tree.with_overrides(entries, |tree| {
        assert_eq!(tree.table_style(left).border(), excluded.widths);
        assert_eq!(tree.table_style(right).border(), state.used_widths(right));
    });
    assert_eq!(
        tree.table_style(left).border().right,
        LengthPercentage::length(2.0)
    );
}

#[test]
fn border_state_mixes_width_without_replacing_paint() {
    let mut doc = Document::new();
    let cell = collapsed_cell(
        &mut doc,
        collapsed_candidate(BorderStyle::Solid, 2.0, CssColor::BLACK),
    );
    let grid = TableGrid {
        n_cols: 1,
        rows: vec![0],
        cells: vec![make_cell(cell, 0, 0, 1, 1, Dimension::auto())],
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let tree = LayoutSession::bridged(&mut doc, &session_cascade);
    let mut in_place = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    let mut remaining = in_place.clone();
    let first = collapsed_candidate(BorderStyle::Solid, 11.0, CssColor::BLACK);
    let second = collapsed_candidate(BorderStyle::Double, 29.0, CssColor::BLACK);
    in_place.set_side(
        cell,
        super::super::CellBorderSide::Top,
        first.border,
        first.taffy_width,
    );
    remaining.set_side(
        cell,
        super::super::CellBorderSide::Top,
        second.border,
        second.taffy_width,
    );
    let epoch = tree.layout_cache_context.publication_epoch();
    let columns = super::super::ColumnsInPlace::new(&grid, 7.0, 0.0, in_place, remaining)
        .with_row_overlaps(&tree, &grid, &[false], &Edges::ZERO, None);
    assert_eq!(
        columns.in_place.cell(cell).unwrap().widths.top,
        LengthPercentage::length(29.0)
    );
    assert_eq!(
        columns.in_place.cell(cell).unwrap().paint.unwrap().top,
        first.border
    );
    assert_eq!(
        columns.remaining.cell(cell).unwrap().paint.unwrap().top,
        second.border
    );
    assert_eq!(tree.layout_cache_context.publication_epoch(), epoch);
    assert_eq!(
        tree.table_style(cell).border().top,
        LengthPercentage::length(2.0)
    );
    assert_eq!(tree.nodes[cell].collapsed_border, None);
}

#[test]
fn border_state_missing_computed_border_keeps_retained_width() {
    let mut doc = Document::new();
    let cell = bordered_cell(&mut doc, 7.0);
    let grid = TableGrid {
        n_cols: 1,
        rows: vec![0],
        cells: vec![make_cell(cell, 0, 0, 1, 1, Dimension::auto())],
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut tree = LayoutSession::bridged(&mut doc, &session_cascade);
    // The cell has a width but no computed border to contribute as a candidate.
    tree.nodes[cell].computed_border = None;
    let mut state = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    super::super::resolve_collapsed_borders(
        &tree,
        &mut state,
        &grid,
        &CellIndex::new(&grid),
        (0, false),
    );
    assert_eq!(
        state.cell(cell).unwrap().widths.left,
        LengthPercentage::length(7.0)
    );
    assert!(state.entries(&tree).is_empty());
    assert_eq!(state.cell(cell).unwrap().paint, None);
    let metrics = state.centered_metrics_before_table_edges(&tree, &grid, 0, None);
    state.install_centered_metrics(metrics);
    // Centered, the cell holds the inner half of each retained width.
    let entries = state.entries(&tree);
    assert_eq!(entries.len(), 4);
    tree.with_overrides(entries, |tree| {
        assert_eq!(
            tree.table_style(cell).border(),
            Edges {
                top: LengthPercentage::length(3.5),
                right: LengthPercentage::length(3.5),
                bottom: LengthPercentage::length(3.5),
                left: LengthPercentage::length(3.5),
            }
        );
    });
}

#[test]
fn filtered_grid_resolves_the_same_shared_edges_and_corners_as_a_fresh_grid() {
    let mut doc = Document::new();
    let [a, hidden, b, c] = [2.0, 17.0, 9.0, 4.0].map(|width| {
        collapsed_cell(
            &mut doc,
            collapsed_candidate(BorderStyle::Solid, width, CssColor::BLACK),
        )
    });
    let row = |nodes: &[usize]| TableGrid {
        n_cols: nodes.len() as u16,
        rows: vec![0],
        cells: nodes
            .iter()
            .enumerate()
            .map(|(col, &node)| make_cell(node, 0, col as u16, 1, 1, Dimension::auto()))
            .collect(),
        col_widths: vec![],
        merged_columns: Vec::new(),
    };
    let full = row(&[a, hidden, b, c]);
    let shown = row(&[a, b, c]);
    let cascade = crate::layout::test_support::cascaded(&doc);
    let tree = LayoutSession::bridged(&mut doc, &cascade);
    let frame = super::super::BorderFrame::physical();
    let mut retained = BorderState::authored(&tree, &full, frame);
    let mut fresh = BorderState::authored(&tree, &shown, frame);
    let resolve = |state: &mut BorderState, grid: &TableGrid| {
        super::super::resolve_collapsed_borders(
            &tree,
            state,
            grid,
            &CellIndex::new(grid),
            (0, false),
        );
    };
    resolve(&mut retained, &full);
    let excluded = retained.cell(hidden).unwrap().clone();
    retained.reset_authored(&tree, &shown);
    resolve(&mut retained, &shown);
    resolve(&mut fresh, &shown);
    assert_eq!(retained.cell(hidden), Some(&excluded));
    for node in [a, b, c] {
        assert_eq!(retained.cell(node), fresh.cell(node));
    }
    assert_eq!(
        retained.cell(a).unwrap().widths.right,
        LengthPercentage::length(9.0)
    );
}

#[test]
fn repeated_placements_share_the_border_winners_for_their_node() {
    let mut doc = Document::new();
    let [thin, thick] = [2.0, 9.0].map(|width| {
        collapsed_cell(
            &mut doc,
            collapsed_candidate(BorderStyle::Solid, width, CssColor::BLACK),
        )
    });
    let grid = TableGrid {
        n_cols: 3,
        rows: vec![0],
        cells: vec![
            make_cell(thin, 0, 0, 1, 1, Dimension::auto()),
            make_cell(thick, 0, 1, 1, 1, Dimension::auto()),
            make_cell(thin, 0, 2, 1, 1, Dimension::auto()),
        ],
        col_widths: Vec::new(),
        merged_columns: Vec::new(),
    };
    let cascade = crate::layout::test_support::cascaded(&doc);
    let tree = LayoutSession::bridged(&mut doc, &cascade);
    let mut state = BorderState::authored(&tree, &grid, super::super::BorderFrame::physical());
    super::super::resolve_collapsed_cell_borders(&tree, &mut state, &grid, &CellIndex::new(&grid));
    let widths = state.cell(thin).unwrap().widths;
    assert_eq!(widths.left, LengthPercentage::length(9.0));
    assert_eq!(widths.right, LengthPercentage::length(9.0));
    let (paint, _) = state
        .painted_side(0, &grid.cells[0], super::super::CellBorderSide::Right)
        .unwrap();
    assert_eq!(paint.width().px(), 9.0);
}
