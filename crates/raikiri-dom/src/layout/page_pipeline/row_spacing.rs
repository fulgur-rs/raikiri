//! Truncate the vertical border spacing of a table at an unforced page break.
//!
//! Chromium cuts the block-direction `border-spacing` of a table where a page
//! breaks in it, as it cuts margins: a row whose spacing above it holds the
//! page edge starts at the top of the page, and the spacing below the last row
//! of a table that has no block-end padding or border ends with the page,
//! rather than spilling onto a page of its own.

use super::{
    CascadeResult, Document, IfcBoxShifts, PageOrigins, current_abs_y, is_out_of_flow_positioned,
};
use crate::layout::context::LayoutSession;
use raikiri_style::property::{BorderCollapseValue, CaptionSideValue, DisplayValue, FloatValue};

/// The vertical spacing between the rows of the block-level table `table`,
/// when the table separates its borders and the spacing is positive. An
/// inline table sits whole on its line, which keeps the spacing.
fn separated_spacing(document: &Document, table: usize) -> Option<f32> {
    if document.nodes[table].display() != DisplayValue::Table {
        return None;
    }
    let node = document.ifc_layout_node(table)?;
    if node.border_collapse == BorderCollapseValue::Collapse {
        return None;
    }
    let gap = node.border_spacing.vertical.0;
    (gap.is_finite() && gap > 0.001).then_some(gap)
}

/// Whether `table` and every box around it stay in the normal flow: a
/// floated or absolutely positioned box does not carry the flow after it,
/// so cutting spacing inside it must not move that flow.
fn in_normal_flow(document: &Document, cascade: &CascadeResult, table: usize) -> bool {
    std::iter::once(table)
        .chain(document.ancestors(table))
        .all(|id| {
            !is_out_of_flow_positioned(document, id)
                && cascade
                    .computed
                    .get(id)
                    .is_none_or(|values| values.float == FloatValue::None)
        })
}

/// The topmost and the bottommost row of `table`, or `None` when it has no
/// row or holds content outside its rows (anonymous or generated cells),
/// whose rows are not all boxes of their own.
///
/// Pagination asks for every row near a page end, so the answer for each
/// table is kept for the pass: pagination moves rows but never reorders
/// them.
fn first_and_last_rows(document: &Document, table: usize) -> Option<(usize, usize)> {
    if let Some(&ends) = document.table_objects.row_ends.borrow().get(&table) {
        return ends;
    }
    let ends = scan_first_and_last_rows(document, table);
    document
        .table_objects
        .row_ends
        .borrow_mut()
        .insert(table, ends);
    ends
}

fn scan_first_and_last_rows(document: &Document, table: usize) -> Option<(usize, usize)> {
    if document.anonymous_table_cells(table).next().is_some() {
        return None;
    }
    let is_row = |id: usize| {
        !document.nodes[id].is_display_none()
            && document.nodes[id].display() == DisplayValue::TableRow
    };
    let mut rows = Vec::new();
    for child in document.children_through_contents(table) {
        if document.nodes[child].is_display_none() {
            continue;
        }
        match document.nodes[child].display() {
            DisplayValue::TableRow => rows.push(child),
            DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup => {
                if document.anonymous_table_cells(child).next().is_some() {
                    return None;
                }
                rows.extend(
                    document
                        .children_through_contents(child)
                        .into_iter()
                        .filter(|&row| is_row(row)),
                );
            }
            _ => {}
        }
    }
    let tops: Vec<(f32, usize)> = rows
        .into_iter()
        .map(|row| (current_abs_y(document, row), row))
        .collect();
    let first = tops.iter().min_by(|a, b| a.0.total_cmp(&b.0))?.1;
    let last = tops.iter().max_by(|a, b| a.0.total_cmp(&b.0))?.1;
    Some((first, last))
}

/// How far the row `row`, whose top is at `effective_y` in the flow on page
/// `natural_page`, moves up when the page edge falls in the border spacing
/// between it and the row above it: to the top of the page. `None` when the
/// row is the first of its table, a cell of an earlier row spans it, or the
/// edge is not in the spacing.
///
/// The spacing is the gap between the two rows wherever pagination put them,
/// since every move below the row above it moved this row too.
pub(super) fn truncated_spacing_above(
    document: &Document,
    cascade: &CascadeResult,
    page_origins: &PageOrigins,
    row: usize,
    effective_y: f32,
    natural_page: u32,
) -> Option<f32> {
    if natural_page == 0 || document.nodes[row].display() != DisplayValue::TableRow {
        return None;
    }
    let table = document.table_of_row(row)?;
    let gap = separated_spacing(document, table)?;
    let page_top = page_origins.origin(natural_page);
    if effective_y - gap > page_top + 0.001 || effective_y <= page_top + 0.001 {
        return None;
    }
    // A cell of an earlier row that spans this row stays where it is.
    if crate::layout::table::row_moves::row_beside_spanning_cell(document, table, row)
        || !in_normal_flow(document, cascade, table)
    {
        return None;
    }
    let (first, _) = first_and_last_rows(document, table)?;
    (first != row).then_some(page_top - effective_y)
}

/// How much of the border spacing below the row `row`, which ends at
/// `row_end` in the flow on the page that ends at `page_end`, that page end
/// cuts off when the row is the last of its table (see [`closing_spacing`]):
/// the spacing gives way so that the block-end padding and border of the
/// table end with the page, and goes whole when they do not fit after the row
/// either. `None` when the table ends on the page.
pub(super) fn truncated_spacing_below(
    document: &Document,
    cascade: &CascadeResult,
    row: usize,
    row_end: f32,
    page_end: f32,
) -> Option<(usize, f32)> {
    if document.nodes[row].display() != DisplayValue::TableRow {
        return None;
    }
    let table = document.table_of_row(row)?;
    let gap = separated_spacing(document, table)?;
    let layout = &document.nodes[table].layout;
    let cut = (row_end + gap + layout.padding.bottom + layout.border.bottom - page_end).min(gap);
    if cut <= 0.001 {
        return None;
    }
    let closing = closing_spacing(document, cascade, table)?;
    (closing.last_row == row).then_some((table, cut))
}

/// The border spacing below the last row of a table, which a page edge may
/// cut.
#[derive(Clone, Copy)]
pub(super) struct ClosingSpacing {
    pub(super) last_row: usize,
    pub(super) gap: f32,
}

/// The border spacing below the last row of the table `table`, when the
/// table separates its borders and nothing but its block-end padding and
/// border follow that spacing: no caption below the rows. A page edge may cut
/// that spacing (see [`truncated_spacing_below`]), so it reaches no page and
/// takes no room of its own.
pub(super) fn closing_spacing(
    document: &Document,
    cascade: &CascadeResult,
    table: usize,
) -> Option<ClosingSpacing> {
    let gap = separated_spacing(document, table)?;
    if !in_normal_flow(document, cascade, table) {
        return None;
    }
    let caption_below = document
        .children_through_contents(table)
        .into_iter()
        .any(|child| {
            document.nodes[child].display() == DisplayValue::TableCaption
                && !document.nodes[child].is_display_none()
                && cascade.computed[child].caption_side == CaptionSideValue::Bottom
        });
    if caption_below {
        return None;
    }
    let (_, last_row) = first_and_last_rows(document, table)?;
    Some(ClosingSpacing { last_row, gap })
}

/// The box that moves when the spacing above the row `row` is cut: the row
/// group that holds it when the row is its first, so that the group's top
/// follows the row, and the row itself otherwise.
pub(super) fn spacing_box(document: &Document, row: usize) -> usize {
    let Some(group) = document.layout_parent_of(row).filter(|&parent| {
        matches!(
            document.nodes[parent].display(),
            DisplayValue::TableRowGroup
                | DisplayValue::TableHeaderGroup
                | DisplayValue::TableFooterGroup
        ) && !document.is_anonymous_table(parent)
    }) else {
        return row;
    };
    let first = document
        .children_through_contents(group)
        .into_iter()
        .filter(|&id| {
            !document.nodes[id].is_display_none()
                && document.nodes[id].display() == DisplayValue::TableRow
        })
        .min_by(|&a, &b| current_abs_y(document, a).total_cmp(&current_abs_y(document, b)));
    if first == Some(row) { group } else { row }
}

/// Cuts `cut` off the border spacing below the last row of `table` (see
/// [`truncated_spacing_below`]) and shortens the boxes around the table that
/// follow its height. Returns the ancestors that held the flow after them
/// where it was (see [`super::shrink_ancestors_after_content_change`]).
pub(super) fn cut_spacing_below(
    document: &mut LayoutSession<'_>,
    cascade: &CascadeResult,
    table: usize,
    cut: f32,
    flow_root: usize,
) -> Vec<(usize, f32)> {
    let layout = &mut document.nodes[table].layout;
    layout.size.height = (layout.size.height - cut).max(0.0);
    if let Some(grid) = &mut document.nodes[table].table_grid_box {
        grid.height = (grid.height - cut).max(0.0);
    }
    document.mark_pagination_extent_dirty(table);
    document.table_objects.cut_bottom_spacing.insert(table, cut);
    super::shrink_ancestors_after_content_change(
        document,
        cascade,
        table,
        -cut,
        -cut,
        flow_root,
        &IfcBoxShifts::default(),
        None,
    )
}

/// How far the first row `row` of a table, whose top is at `effective_y` in
/// the flow on page `natural_page` and `lead` below the table's top edge (see
/// `table_row_leads`), moves down when that page's top edge falls in the
/// lead: the table's top edges and spacing then start the page with the row,
/// rather than standing alone at the end of the page before. A lead that
/// holds more than those edges and that spacing, as content outside the rows
/// above the row, is left alone.
pub(super) fn kept_lead_below(
    document: &Document,
    cascade: &CascadeResult,
    page_origins: &PageOrigins,
    (row, lead): (usize, f32),
    effective_y: f32,
    natural_page: u32,
) -> Option<f32> {
    if natural_page == 0 || lead <= 0.001 {
        return None;
    }
    let table = document.table_of_row(row)?;
    let layout = &document.nodes[table].layout;
    let gap = separated_spacing(document, table).unwrap_or(0.0);
    if lead > layout.border.top + layout.padding.top + gap + 0.001 {
        return None;
    }
    let page_top = page_origins.origin(natural_page);
    (effective_y > page_top + 0.001
        && effective_y - lead < page_top - 0.001
        && in_normal_flow(document, cascade, table))
    .then_some(page_top + lead - effective_y)
}
