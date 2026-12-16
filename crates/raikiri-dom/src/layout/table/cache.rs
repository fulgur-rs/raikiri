use std::collections::HashMap;
use std::rc::Rc;

use super::*;

// Layout sessions own these entries. Bridging computed styles and changing
// pagination axes clear them before prepared styles or anonymous keys change.
// Border preparation depends on authored border inputs, collapse/visibility,
// writing mode and topology; a separated or empty table's also depends on the
// parent width and the table border. A collapsing table with cells centers
// its borders on the grid lines, which neither changes, so its entry keys on
// neither: the used table border it publishes is its output. Temporary size
// probes do not change those inputs, except which columns the grid merges
// away, so the entry keys on those. External temporary table-border changes
// must clear this cache; publishing resolved borders is an output, not an input.
#[derive(Debug, Default)]
pub(in crate::layout) struct TableCache {
    publication_epoch: Option<crate::layout::cache_context::CacheEpoch>,
    grids: HashMap<usize, TableGrid>,
    borders: HashMap<
        usize,
        (
            BorderKey,
            crate::layout::cache_context::CacheEpoch,
            Rc<PreparedBorders>,
        ),
    >,
}

impl TableCache {
    pub(in crate::layout) fn centered_edges(
        &self,
        table: usize,
        epoch: crate::layout::cache_context::CacheEpoch,
    ) -> Option<Edges<f32>> {
        self.borders
            .get(&table)
            .filter(|(_, cached_epoch, _)| {
                *cached_epoch == epoch && self.publication_epoch == Some(epoch)
            })
            .and_then(|(_, _, prepared)| prepared.borders.as_ref()?.centered_outer())
    }

    fn synchronize(&mut self, epoch: crate::layout::cache_context::CacheEpoch) {
        if self.publication_epoch != Some(epoch) {
            self.clear();
            self.publication_epoch = Some(epoch);
        }
    }

    pub(in crate::layout) fn clear(&mut self) {
        self.grids.clear();
        self.borders.clear();
    }
}

#[derive(Debug, PartialEq)]
struct BorderKey {
    parent_width: Option<u32>,
    table_border: [u32; 4],
    /// The columns the grid left out. Size probes can change which columns
    /// a table merges (a fixed table probed at `auto` width merges its
    /// unsized empty columns) without a new epoch.
    merged_columns: Vec<bool>,
}

#[derive(Debug)]
pub(super) struct PreparedBorders {
    pub(super) collapsed_rows: Vec<bool>,
    pub(super) collapsed_cols: Vec<bool>,
    pub(super) columns_in_place: Option<ColumnsInPlace>,
    pub(super) collapsed: CollapsedLines,
    pub(super) borders: Option<BorderState>,
}

pub(super) fn table_grid(
    doc: &mut LayoutSession<'_>,
    table_idx: usize,
) -> Result<TableGrid, raikiri_traits::LayoutError> {
    doc.sync_layout_cache_mutations();
    doc.context
        .table_cache
        .synchronize(doc.document.layout_cache_context.publication_epoch());
    let Some(template) = doc.context.table_cache.grids.get(&table_idx) else {
        let grid = build_table_placement(doc, table_idx)?;
        doc.context
            .table_cache
            .grids
            .insert(table_idx, grid.clone());
        return Ok(finish_table_grid(doc, table_idx, grid));
    };
    let mut grid = TableGrid {
        n_cols: template.n_cols,
        rows: template.rows.clone(),
        cells: template.cells.clone(),
        col_widths: collect_col_widths(doc, table_idx)?,
        merged_columns: Vec::new(),
    };
    // Intrinsic-size probes temporarily override retained sizes. Keep their
    // current values while sharing only the immutable placement topology;
    // the columns the table leaves out depend on those sizes, so they are
    // removed again on each use.
    for cell in &mut grid.cells {
        (cell.specified_width, cell.specified_min_width) = cell_specified_widths(doc, cell.node_id);
    }
    Ok(finish_table_grid(doc, table_idx, grid))
}

pub(super) fn prepared_borders(
    doc: &mut LayoutSession<'_>,
    table_idx: usize,
    grid: &TableGrid,
    parent_width: Option<f32>,
    table_border: Edges<f32>,
) -> Rc<PreparedBorders> {
    doc.sync_layout_cache_mutations();
    doc.context
        .table_cache
        .synchronize(doc.document.layout_cache_context.publication_epoch());
    let epoch = doc.document.layout_cache_context.publication_epoch();
    let collapse = doc.nodes[table_idx].border_collapse == BorderCollapseValue::Collapse;
    // A collapsing table with cells centers its borders on the grid lines:
    // the result depends on the cells, rows, columns and the table's authored
    // border alone, not on the used table border or the containing block, so
    // the pass that publishes the table's used border and the layout share it.
    let centered = collapse && !grid.rows.is_empty() && grid.n_cols > 0;
    let key = if centered {
        BorderKey {
            parent_width: None,
            table_border: [0.0f32; 4].map(f32::to_bits),
            merged_columns: grid.merged_columns.clone(),
        }
    } else {
        BorderKey {
            parent_width: parent_width.map(f32::to_bits),
            table_border: [
                table_border.left,
                table_border.right,
                table_border.top,
                table_border.bottom,
            ]
            .map(f32::to_bits),
            merged_columns: grid.merged_columns.clone(),
        }
    };
    if let Some((cached_key, cached_epoch, prepared)) =
        doc.context.table_cache.borders.get(&table_idx)
        && *cached_key == key
        && *cached_epoch == epoch
    {
        return Rc::clone(prepared);
    }
    let vertical_writing = table_writing_mode(doc, table_idx).is_vertical();
    let mut borders = collapse.then(|| {
        BorderState::authored(
            doc,
            grid,
            BorderFrame::new(
                table_writing_mode(doc, table_idx),
                columns_run_backwards(doc, table_idx),
            ),
        )
    });
    let cell_index =
        (collapse && !grid.rows.is_empty() && grid.n_cols > 0).then(|| CellIndex::new(grid));
    let collapsed_rows = collapsed_rows(doc, grid);
    if let Some(index) = cell_index.as_ref() {
        let state = borders.as_mut().expect("collapsed border state");
        resolve_centered_borders(doc, state, grid, index, table_idx, parent_width);
    }
    let collapsed_cols = collapsed_columns(doc, table_idx, grid);
    // A vertical table stacks its columns along the block axis, which the
    // collapsed border rules here do not model: its borders resolve as if
    // every column showed.
    let border_cols = if vertical_writing {
        vec![false; usize::from(grid.n_cols)]
    } else {
        collapsed_cols.clone()
    };
    let columns_collapse = border_cols.contains(&true);
    // Collapsed rows and columns take no part in border conflict resolution:
    // the tracks around them, and the table edge, resolve against each other.
    let shown = (cell_index.is_some() && (columns_collapse || collapsed_rows.contains(&true)))
        .then(|| {
            without_collapsed_columns(
                &without_collapsed_rows(grid, &collapsed_rows),
                &border_cols,
                true,
            )
        });
    let shown_index = shown
        .as_ref()
        .filter(|shown| !shown.rows.is_empty() && shown.n_cols > 0)
        .map(CellIndex::new);
    // Container metrics, split so collapse can substitute collapsed outer
    // borders for the table's own border widths (CSS 2.1 §17.6.2 — the table
    // border participates in conflict resolution with edge cells).
    // The columns that collapse still set the widths the rows are measured at,
    // so the borders around them are read before they are left out.
    let borders_in_place = shown
        .as_ref()
        .filter(|_| cell_index.is_some() && columns_collapse)
        .map(|shown| {
            border_width_with_columns_in_place(
                doc,
                borders.as_mut().expect("collapsed border state"),
                grid,
                &collapsed_rows,
                shown,
                table_idx,
                (&table_border, parent_width),
            )
        });
    // The paint of the cells that show is resolved again over the grid they
    // form; their used widths stay the centered halves of the whole grid.
    if let (Some(shown), Some(shown_index)) = (shown.as_ref(), shown_index.as_ref()) {
        resolve_collapsed_borders(
            doc,
            borders.as_mut().expect("collapsed border state"),
            shown,
            shown_index,
            (table_idx, columns_collapse),
        );
    }
    let columns_in_place = shown.as_ref().zip(borders_in_place).map(
        |(shown, (border_width, overlap_width, in_place))| {
            ColumnsInPlace::new(
                shown,
                border_width,
                overlap_width,
                in_place,
                borders.as_ref().expect("collapsed border state").clone(),
            )
            .with_row_overlaps(doc, grid, &collapsed_rows, &table_border, parent_width)
        },
    );
    // Collapsed grid lines (collapse only; separate keeps zero overlaps so
    // the positioning path below is shared).
    // Collapsed rows keep their measured contribution to the columns and to
    // spanning cells, then lose their height and spacing (CSS Tables 3,
    // "Visibility-collapse rendering"). Their lines come from the rows that
    // remain: the rows around a collapsed run meet at their resolved line,
    // and a run at either end of the table leaves no line behind.
    let kept_rows: Vec<usize> = (0..collapsed_rows.len())
        .filter(|&row| !collapsed_rows[row])
        .collect();
    let mut collapsed = match (cell_index.as_ref(), shown.as_ref(), shown_index.as_ref()) {
        (None, ..) => CollapsedLines::separate(&table_border),
        (Some(index), None, _) => compute_collapsed_lines(
            doc,
            borders.as_ref().expect("collapsed border state"),
            grid,
            index,
            &table_border,
            parent_width,
        ),
        (Some(_), Some(shown), Some(shown_index)) => {
            let lines = compute_collapsed_lines(
                doc,
                borders.as_ref().expect("collapsed border state"),
                shown,
                shown_index,
                &table_border,
                parent_width,
            );
            let kept_cols: Vec<usize> = (0..border_cols.len())
                .filter(|&column| !border_cols[column])
                .collect();
            let mut row_overlaps = vec![0.0; grid.rows.len() - 1];
            for (line, rows) in lines.row_overlaps.iter().zip(kept_rows.windows(2)) {
                row_overlaps[rows[0]] = *line;
            }
            if let Some(columns) = columns_in_place.as_ref() {
                columns.raise_row_overlaps(&kept_rows, &mut row_overlaps);
            }
            let mut col_overlaps = vec![0.0; usize::from(grid.n_cols) - 1];
            for (line, columns) in lines.col_overlaps.iter().zip(kept_cols.windows(2)) {
                col_overlaps[columns[0]] = *line;
            }
            CollapsedLines {
                row_overlaps,
                col_overlaps,
                ..lines
            }
        }
        // Nothing shows, so no cell border meets the table's own.
        (Some(_), Some(_), None) => {
            let mut row_overlaps = vec![0.0; grid.rows.len() - 1];
            if let Some(columns) = columns_in_place.as_ref() {
                columns.raise_row_overlaps(&kept_rows, &mut row_overlaps);
            }
            CollapsedLines {
                col_overlaps: vec![0.0; usize::from(grid.n_cols) - 1],
                row_overlaps,
                outer_left: table_border.left,
                outer_right: table_border.right,
                outer_top: table_border.top,
                outer_bottom: table_border.bottom,
            }
        }
    };
    if let Some(outer) = borders.as_ref().and_then(BorderState::centered_outer) {
        collapsed.outer_left = outer.left;
        collapsed.outer_right = outer.right;
        collapsed.outer_top = outer.top;
        collapsed.outer_bottom = outer.bottom;
        collapsed.row_overlaps.fill(0.0);
        collapsed.col_overlaps.fill(0.0);
    }
    let prepared = Rc::new(PreparedBorders {
        collapsed_rows,
        collapsed_cols,
        columns_in_place,
        collapsed,
        borders,
    });
    doc.context
        .table_cache
        .borders
        .insert(table_idx, (key, epoch, Rc::clone(&prepared)));
    prepared
}

/// Give every table whose borders collapse the used widths of its own border:
/// the outer half of the widest line along each of its edges
/// ([`BorderState::centered_outer`]). The box around the cells is then the
/// one the boxes around the table size and place, so a width the table states
/// for its content box adds those halves rather than the border it declares.
pub(in crate::layout) fn publish_centered_table_borders(doc: &mut LayoutSession<'_>) {
    use raikiri_layout_style::{LengthProperty as P, OwnedPropertyOverride as O};
    use raikiri_style::ComputedLengthPercentageOrAuto as L;
    let tables: Vec<usize> = (0..doc.nodes.len())
        .filter(|&idx| {
            doc.nodes[idx].formatting_context == crate::node::FormattingContext::Table
                && doc.nodes[idx].border_collapse == BorderCollapseValue::Collapse
                && doc.nodes.box_key(idx).is_some()
                // A table in a subtree that generates no boxes is never laid
                // out.
                && !doc
                    .inclusive_ancestors(idx)
                    .any(|ancestor| doc.nodes[ancestor].display() == DisplayValue::None)
        })
        .collect();
    for table in tables {
        // A grid the limits refuse is refused again, and reported, by layout.
        let outer = table_grid(doc, table).ok().and_then(|grid| {
            let border = resolve_table_rect(&doc.table_style(table).border(), Size::NONE);
            let prepared = prepared_borders(doc, table, &grid, None, border);
            prepared
                .borders
                .as_ref()
                .and_then(BorderState::centered_outer)
        });
        let Some(outer) = outer else {
            continue;
        };
        doc.table_layout_node_mut(table)
            .flags
            .insert(crate::node::NodeFlags::CENTERED_COLLAPSED_TABLE);
        for (property, width) in [
            (P::BorderTop, outer.top),
            (P::BorderRight, outer.right),
            (P::BorderBottom, outer.bottom),
            (P::BorderLeft, outer.left),
        ] {
            doc.record_pass_override(
                table,
                O::length(property, L::Px(width), true).expect("physical table border"),
            );
        }
    }
}
