use super::*;
use raikiri_style::ComputedLengthPercentageOrAuto;

use super::super::{BORDER_RESOLUTIONS, GRID_BUILDS};

pub(super) fn fixture(rows: usize, columns: usize) -> (Document, usize, usize) {
    let mut doc = Document::new();
    let table = append_grid_part(
        &mut doc,
        0,
        "table",
        DisplayValue::Table,
        "display:table;border-collapse:collapse;border:3px solid red",
    );
    let mut first = 0;
    for _ in 0..rows {
        let row = append_grid_part(
            &mut doc,
            table,
            "tr",
            DisplayValue::TableRow,
            "display:table-row",
        );
        for _ in 0..columns {
            let cell = append_grid_part(
                &mut doc,
                row,
                "td",
                DisplayValue::TableCell,
                "display:table-cell;width:20px;height:10px;border:2px solid blue",
            );
            if first == 0 {
                first = cell;
            }
        }
    }
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
    (doc, table, first)
}

#[test]
fn repeated_table_probes_build_grid_and_resolve_borders_once() {
    for (rows, columns) in [(2, 2), (32, 16), (64, 16)] {
        let (mut doc, table, _) = fixture(rows, columns);
        GRID_BUILDS.with(|count| count.set(0));
        BORDER_RESOLUTIONS.with(|count| count.set(0));
        let session_cascade = crate::layout::test_support::cascaded(&doc);
        let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
        let input = column_probe_input();
        let first = compute_table_layout_in_session(&mut session, table.into(), input);
        for _ in 0..4 {
            let output = compute_table_layout_in_session(&mut session, table.into(), input);
            assert_eq!(output.size, first.size);
        }
        assert!(session.context.table_layout_error.is_none());
        let builds = GRID_BUILDS.with(|count| count.get());
        let resolutions = BORDER_RESOLUTIONS.with(|count| count.get());
        eprintln!(
            "{rows}x{columns}, five probes: grid builds={builds}, border resolutions={resolutions}"
        );
        assert_eq!(builds, 1);
        assert_eq!(resolutions, 1);
    }
}

#[test]
fn width_changes_keep_the_grid_and_the_centered_borders() {
    // Collapsed borders centered on the grid lines do not depend on the
    // width the table is laid out at, so they resolve once.
    let (mut doc, table, _) = fixture(2, 2);
    GRID_BUILDS.with(|count| count.set(0));
    BORDER_RESOLUTIONS.with(|count| count.set(0));
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    session.record_pass_override(
        table,
        width_override(ComputedLengthPercentageOrAuto::Percent(100.0)),
    );
    let mut input = column_probe_input();
    let mut widths = Vec::new();
    for basis in [100.0, 200.0, 100.0] {
        input.parent_size.width = Some(basis);
        input.known_dimensions.width = Some(basis);
        widths.push(
            compute_table_layout_in_session(&mut session, table.into(), input)
                .size
                .width,
        );
    }
    assert_eq!(widths, [100.0, 200.0, 100.0]);
    assert_eq!(GRID_BUILDS.with(|count| count.get()), 1);
    assert_eq!(BORDER_RESOLUTIONS.with(|count| count.get()), 1);
}

#[test]
fn size_probe_does_not_cache_cell_layout_or_temporary_widths() {
    let (mut doc, table, first) = fixture(1, 1);
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    let mut input = column_probe_input();
    input.run_mode = RunMode::ComputeSize;
    let narrow = compute_table_layout_in_session(&mut session, table.into(), input);
    session.record_pass_override(
        first,
        width_override(ComputedLengthPercentageOrAuto::Px(100.0)),
    );
    session.table_layout_node_mut(first).cache.clear();
    input.run_mode = RunMode::PerformLayout;
    let wide = compute_table_layout_in_session(&mut session, table.into(), input);
    assert!(wide.size.width > narrow.size.width);
    // The cell's box adds the inner halves of the table's 3px edge lines to
    // its content width.
    assert_eq!(session.nodes[first].layout.size.width, 103.0);
    session.record_pass_override(
        first,
        width_override(ComputedLengthPercentageOrAuto::Px(20.0)),
    );
    session.table_layout_node_mut(first).cache.clear();
    let restored = compute_table_layout_in_session(&mut session, table.into(), input);
    assert_eq!(restored.size, narrow.size);
    assert_eq!(session.nodes[first].layout.size.width, 23.0);
}

#[test]
fn new_session_and_rebridging_observe_dom_spans_and_changed_borders() {
    let (mut doc, table, first) = fixture(1, 2);
    let input = column_probe_input();
    let original = with_layout_session(&mut doc, |session| {
        compute_table_layout_in_session(session, table.into(), input)
    });
    doc.set_element_attribute(first, "colspan", "2").unwrap();
    doc.set_element_attribute(
        first,
        "style",
        "display:table-cell;width:60px;height:10px;border:8px solid green",
    )
    .unwrap();
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    let changed = compute_table_layout_in_session(&mut session, table.into(), input);
    assert!(changed.size.width > original.size.width);
    assert_eq!(
        session.nodes[first]
            .collapsed_border
            .unwrap()
            .left
            .width()
            .px(),
        8.0
    );
    // Bridging again can replace anonymous objects and reuse keys. A session
    // reads one cascade, so the restyled document is bridged in a new one.
    drop(session);
    doc.set_element_attribute(first, "colspan", "1").unwrap();
    doc.set_element_attribute(
        first,
        "style",
        "display:table-cell;width:20px;height:10px;border:2px solid blue",
    )
    .unwrap();
    let restored = with_layout_session(&mut doc, |session| {
        compute_table_layout_in_session(session, table.into(), input)
    });
    assert_eq!(restored.size, original.size);
}

#[test]
fn collapsed_column_probes_restore_the_same_borders_and_cell_geometry() {
    let (mut doc, table, first) = fixture(2, 3);
    append_grid_part(
        &mut doc,
        table,
        "col",
        DisplayValue::TableColumn,
        "display:table-column;visibility:collapse",
    );
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    let input = column_probe_input();
    let original = compute_table_layout_in_session(&mut session, table.into(), input);
    let geometry = session.nodes[first + 1].layout;
    let grid = super::super::build_table_grid(&session, table).unwrap();
    let borders = super::super::snapshot_borders(&session, &grid);
    for _ in 0..3 {
        let repeated = compute_table_layout_in_session(&mut session, table.into(), input);
        assert_eq!(repeated.size, original.size);
        assert_eq!(session.nodes[first + 1].layout, geometry);
        let repeated_borders = super::super::snapshot_borders(&session, &grid);
        assert_eq!(repeated_borders.cells, borders.cells);
        assert_eq!(repeated_borders.rows, borders.rows);
    }
}

#[test]
fn rebridging_anonymous_tables_does_not_reuse_old_cell_placements() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block;border-spacing:0"));
    let row = append_grid_part(
        &mut doc,
        root,
        "div",
        DisplayValue::TableRow,
        "display:table-row",
    );
    append_grid_part(
        &mut doc,
        row,
        "div",
        DisplayValue::TableCell,
        "display:table-cell;width:20px;height:10px",
    );
    let hidden = doc.append_element(
        Some(row),
        "div",
        Some("display:none;width:50px;height:10px"),
    );
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    crate::layout::bridge::apply_computed_to_style_in_session(&mut session, &computed).unwrap();
    assert_eq!(session.table_objects.tables.len(), 1);
    let table = session.nodes.anonymous_table_key(0);
    let input = column_probe_input();
    for _ in 0..2 {
        assert_eq!(
            compute_table_layout_in_session(&mut session, table.into(), input)
                .size
                .width,
            20.0
        );
    }
    session
        .set_element_attribute(hidden, "style", "display:table-cell;width:50px;height:10px")
        .unwrap();
    session.mark_in_document_flags();
    let computed = cascade(&*session, &build_rule_tree(&*session)).unwrap();
    crate::layout::bridge::apply_computed_to_style_in_session(&mut session, &computed).unwrap();
    assert_eq!(session.nodes.anonymous_table_key(0), table);
    assert_eq!(
        compute_table_layout_in_session(&mut session, table.into(), input)
            .size
            .width,
        70.0
    );
}

#[test]
fn temporary_table_edges_rebuild_topology_on_entry_and_exit() {
    let (mut doc, table, _) = fixture(1, 1);
    GRID_BUILDS.with(|count| count.set(0));
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    super::super::cache::table_grid(&mut session, table).unwrap();
    session.with_resolved_edges(table, 100.0, true, |session| {
        super::super::cache::table_grid(session, table).unwrap();
    });
    super::super::cache::table_grid(&mut session, table).unwrap();
    assert_eq!(GRID_BUILDS.with(|count| count.get()), 3);
}

#[test]
fn cell_measurement_unwind_restores_authored_height() {
    let (mut doc, table, first) = fixture(1, 1);
    let session_cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &session_cascade);
    let mut grid = super::super::cache::table_grid(&mut session, table).unwrap();
    let height = session.table_style(first).size().height;
    session.nodes[first].children.push(usize::MAX - 1);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::super::measure_cell(&mut session, &mut grid.cells[0], 20.0);
    }));
    assert!(result.is_err());
    assert_eq!(session.table_style(first).size().height, height);
}

/// A table with a rowspan, a colspan, block and flex descendants and a nested
/// table, so a cache miss can change the geometry of every kind of box.
///
/// Returns the document, its cascade, the table, a block child and a flex item.
fn descendant_fixture() -> (Document, raikiri_style::CascadeResult, usize, usize, usize) {
    let mut doc = Document::new();
    let table = append_grid_part(
        &mut doc,
        0,
        "table",
        DisplayValue::Table,
        "display:table;width:200px;border-collapse:collapse;border:3px solid red",
    );
    for css in ["display:table-column;width:60px", "display:table-column"] {
        append_grid_part(&mut doc, table, "col", DisplayValue::TableColumn, css);
    }
    let cell_css = "display:table-cell;border:2px solid blue;padding:3px";
    let first_row = append_grid_part(
        &mut doc,
        table,
        "tr",
        DisplayValue::TableRow,
        "display:table-row;height:40px",
    );
    let tall = append_grid_part(&mut doc, first_row, "td", DisplayValue::TableCell, cell_css);
    doc.set_element_attribute(tall, "rowspan", "2").unwrap();
    let block = doc.append_element(
        Some(tall),
        "div",
        Some("display:block;width:50%;height:12px;margin:2px"),
    );
    let flex = doc.append_element(
        Some(tall),
        "div",
        Some("display:flex;width:100%;height:10px"),
    );
    let item = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:20px;height:6px;flex-grow:1"),
    );
    doc.append_element(
        Some(flex),
        "div",
        Some("display:block;width:10px;height:6px"),
    );
    append_grid_part(
        &mut doc,
        first_row,
        "td",
        DisplayValue::TableCell,
        "display:table-cell;border:4px solid green;height:25px",
    );
    let second_row = append_grid_part(
        &mut doc,
        table,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    append_grid_part(
        &mut doc,
        second_row,
        "td",
        DisplayValue::TableCell,
        "display:table-cell;border:1px solid black;height:15px",
    );
    let third_row = append_grid_part(
        &mut doc,
        table,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    let wide = append_grid_part(&mut doc, third_row, "td", DisplayValue::TableCell, cell_css);
    doc.set_element_attribute(wide, "colspan", "2").unwrap();
    let nested = append_grid_part(
        &mut doc,
        wide,
        "table",
        DisplayValue::Table,
        "display:table;border-collapse:collapse;border:1px solid black",
    );
    let nested_row = append_grid_part(
        &mut doc,
        nested,
        "tr",
        DisplayValue::TableRow,
        "display:table-row",
    );
    append_grid_part(
        &mut doc,
        nested_row,
        "td",
        DisplayValue::TableCell,
        "display:table-cell;width:30px;height:9px;border:2px solid black",
    );
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::apply_computed_to_style(&mut doc, &computed).unwrap();
    (doc, computed, table, block, item)
}

/// The geometry and collapsed paint of every box under `root`, in tree order.
fn subtree_geometry(tree: &LayoutSession<'_>, root: usize) -> Vec<String> {
    let mut geometry = Vec::new();
    let mut pending = vec![root];
    while let Some(idx) = pending.pop() {
        let node = &tree.nodes[idx];
        geometry.push(format!(
            "{idx}: {:?} paint={:?}",
            node.layout, node.collapsed_border
        ));
        pending.extend(node.children.iter().rev().copied());
    }
    geometry
}

#[test]
fn table_descendant_geometry_agrees_across_cold_warm_and_forced_miss() {
    for views in [false, true] {
        let (mut doc, cascade, table, block, item) = descendant_fixture();
        let mut tree = if views {
            LayoutSession::with_cascade(&mut doc, &cascade)
        } else {
            LayoutSession::bridged(&mut doc, &cascade)
        };
        if views {
            crate::layout::style_views::tests::prepare_all_layout_views(&mut tree);
        }
        let id = NodeId::from(table);
        let input = column_probe_input();
        GRID_BUILDS.with(|count| count.set(0));
        let cold_output = tree.compute_child_layout_with_block_ctx(id, input, None);
        let cold = subtree_geometry(&tree, table);
        let cold_builds = GRID_BUILDS.with(|count| count.get());
        assert!(
            cold_builds >= 2,
            "{views}: the outer and nested tables build grids"
        );
        assert!(
            cold.len() > 15,
            "{views}: cells, rows and descendants laid out"
        );
        assert_eq!(tree.nodes[block].layout.size.height, 12.0);
        assert_eq!(tree.nodes[item].layout.size.height, 6.0);
        assert!(tree.nodes[item].layout.size.width > 20.0);

        let warm_output = tree.compute_child_layout_with_block_ctx(id, input, None);
        assert_eq!(
            format!("{cold_output:?}"),
            format!("{warm_output:?}"),
            "{views}"
        );
        assert_eq!(subtree_geometry(&tree, table), cold, "{views}: warm");
        assert_eq!(
            GRID_BUILDS.with(|count| count.get()),
            cold_builds,
            "{views}: the warm pass hits the cache"
        );

        tree.layout_cache_context.invalidate();
        tree.context.table_cache.clear();
        let missed_output = tree.compute_child_layout_with_block_ctx(id, input, None);
        assert_eq!(
            format!("{cold_output:?}"),
            format!("{missed_output:?}"),
            "{views}"
        );
        assert_eq!(subtree_geometry(&tree, table), cold, "{views}: forced miss");
        assert!(
            GRID_BUILDS.with(|count| count.get()) >= 2 * cold_builds,
            "{views}: the forced miss lays the tables out again"
        );
        assert_eq!(tree.override_checkpoint(), 0);
    }
}

#[test]
fn isolated_table_edges_clear_topology_on_unwind_without_advancing_the_epoch() {
    let (mut doc, table, _) = fixture(1, 1);
    GRID_BUILDS.with(|count| count.set(0));
    let cascade = crate::layout::test_support::cascaded(&doc);
    let mut session = LayoutSession::bridged(&mut doc, &cascade);
    super::super::cache::table_grid(&mut session, table).unwrap();
    let epoch = session.layout_cache_context.epoch();
    let saved = session.take_layout_cache(table);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        session.with_local_resolved_box_edges(table, 100.0, |session| {
            super::super::cache::table_grid(session, table).unwrap();
            assert_eq!(session.layout_cache_context.epoch(), epoch);
            panic!("isolated table edge unwind");
        });
    }));
    session.restore_layout_cache(table, saved);
    assert!(failed.is_err());
    assert!(session.resolved_edge_basis(table).is_none());
    super::super::cache::table_grid(&mut session, table).unwrap();
    assert_eq!(GRID_BUILDS.with(|count| count.get()), 3);
    assert_eq!(session.layout_cache_context.epoch(), epoch);
}

thread_local! {
    static ROW_MEASURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A 4 by 3 table in the body of a document, after a float when `float_css`
/// is given and with a caption when `caption_css` is: the table's border box
/// as `[x, y, width, height]` and how many times a cell was measured for its
/// rows.
fn block_flow_table(
    table_css: &str,
    float_css: Option<&str>,
    caption_css: Option<&str>,
) -> ([f32; 4], usize) {
    fn count(_: &mut LayoutSession<'_>, _: usize) {
        ROW_MEASURES.with(|count| count.set(count.get() + 1));
    }
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    doc.set_display(html, DisplayValue::Block);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    doc.set_display(body, DisplayValue::Block);
    if let Some(css) = float_css {
        let float = doc.append_element(Some(body), "div", Some(css));
        doc.set_display(float, DisplayValue::Block);
    }
    let table = append_grid_part(&mut doc, body, "table", DisplayValue::Table, table_css);
    if let Some(css) = caption_css {
        append_grid_part(&mut doc, table, "caption", DisplayValue::TableCaption, css);
    }
    for _ in 0..4 {
        let row = append_grid_part(
            &mut doc,
            table,
            "tr",
            DisplayValue::TableRow,
            "display:table-row",
        );
        for _ in 0..3 {
            append_grid_part(
                &mut doc,
                row,
                "td",
                DisplayValue::TableCell,
                "display:table-cell;width:20px;height:10px;border:2px solid blue",
            );
        }
    }
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    ROW_MEASURES.with(|count| count.set(0));
    cell_scope_tests::with_inspector(count, || {
        crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
    });
    let layout = doc.nodes[table].layout;
    (
        [
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height,
        ],
        ROW_MEASURES.with(|count| count.get()),
    )
}

#[test]
fn a_table_in_block_flow_measures_each_cell_for_its_rows_once() {
    // The block measures the table's width before it lays the table out; that
    // measure needs the columns and not the rows.
    let (rect, measures) = block_flow_table("display:table;border-collapse:collapse", None, None);
    assert_eq!(measures, 12);
    assert_eq!(rect, [0.0, 0.0, 68.0, 50.0]);
}

#[test]
fn a_caption_wider_than_the_grid_sets_the_width_a_block_measures() {
    let (rect, measures) = block_flow_table(
        "display:table;border-collapse:collapse",
        None,
        Some("display:table-caption;width:200px;height:5px"),
    );
    assert_eq!(measures, 12);
    assert_eq!(rect, [0.0, 0.0, 200.0, 55.0]);
}

#[test]
fn a_table_with_a_content_sized_minimum_height_keeps_its_size() {
    let (rect, _) = block_flow_table(
        "display:table;border-collapse:collapse;min-height:max-content",
        None,
        None,
    );
    assert_eq!(rect, [0.0, 0.0, 68.0, 50.0]);
}

#[test]
fn a_table_beside_a_float_keeps_its_place_and_size() {
    let (rect, measures) = block_flow_table(
        "display:table;border-collapse:collapse",
        Some("display:block;float:left;width:100px;height:30px"),
        None,
    );
    assert_eq!(rect, [100.0, 0.0, 68.0, 50.0]);
    // One pass for the height the float search asks for, one to lay it out.
    assert_eq!(measures, 24);
}

/// Two rows of three text cells in a table in the body: the table's size
/// and the counts of cell width probes and paragraph scans.
fn text_table(table_css: &str, cell_css: &str) -> ([f32; 2], usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    doc.set_display(html, DisplayValue::Block);
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:10px Ahem"),
    );
    doc.set_display(body, DisplayValue::Block);
    let table = append_grid_part(&mut doc, body, "table", DisplayValue::Table, table_css);
    for texts in [["a", "bb cc", "d"], ["eee", "f", "gg hh ii"]] {
        let row = append_grid_part(
            &mut doc,
            table,
            "tr",
            DisplayValue::TableRow,
            "display:table-row",
        );
        for text in texts {
            let cell = append_grid_part(&mut doc, row, "td", DisplayValue::TableCell, cell_css);
            doc.append_text(cell, text);
        }
    }
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    crate::layout::test_support::with_ahem(&mut doc);
    super::CELL_WIDTH_MEASURES.with(|count| count.set(0));
    crate::layout::layout_single_page(&mut doc, &computed, PageBox::A4).unwrap();
    let size = doc.nodes[table].layout.size;
    (
        [size.width, size.height],
        super::CELL_WIDTH_MEASURES.with(|count| count.get()),
        doc.ifc.as_ref().unwrap().intrinsic_measurements,
    )
}

#[test]
fn a_table_in_block_flow_measures_the_widths_of_a_text_cell_once() {
    // One layout for each of the six cells: it has the paragraph's
    // min-content and max-content widths both, and the block's measure of
    // the table's width and the layout of the table share them.
    assert_eq!(
        text_table("display:table", "display:table-cell"),
        ([160.0, 20.0], 6, 6)
    );
}

#[test]
fn collapsed_borders_measure_a_text_cell_once_for_each_pass() {
    // Resolving the collapsed borders moves the cache generation between the
    // block's measure and the layout, so each pass measures the cells anew.
    // The text and its intrinsic widths stay the same across the two passes.
    assert_eq!(
        text_table(
            "display:table;border-collapse:collapse",
            "display:table-cell;border:1px solid;padding:2px"
        ),
        ([176.0, 31.0], 12, 6)
    );
}

#[test]
fn unchanged_cell_borders_keep_the_widths_measured_for_the_table() {
    // Collapsing the borders changes none of the six cells' edges.
    // The block's measurement and final placement can share the widths.
    assert_eq!(
        text_table(
            "display:table;border-collapse:collapse",
            "display:table-cell"
        ),
        ([160.0, 20.0], 6, 6)
    );
}
