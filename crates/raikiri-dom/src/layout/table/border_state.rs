use super::*;
use crate::node::arena::BoxKey;
use crate::paint_rules::CollapsedCorners;
use raikiri_layout_geometry::Edges;
use raikiri_layout_style::{LengthProperty as P, OwnedPropertyOverride as O};
use raikiri_style::ComputedLengthPercentageOrAuto as L;
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;

/// The bits of an origin that hold a box's order in the table; the bits
/// above them hold its kind. Where collapsed borders of equal width and
/// style meet, the one from the more specific kind of box covers the
/// junction: cell, row, row group, column, column group, then table, as in
/// the conflict resolution of CSS 2.1 §17.6.2.1.
pub(super) const ORIGIN_ORDER_MASK: u32 = (1 << 28) - 1;
const ROW_ORIGIN: u32 = 1 << 28;
const ROW_GROUP_ORIGIN: u32 = 2 << 28;
pub(super) const COLUMN_ORIGIN: u32 = 3 << 28;
pub(super) const COLUMN_GROUP_ORIGIN: u32 = 4 << 28;
pub(super) const TABLE_ORIGIN: u32 = 5 << 28;

/// The full resolved width of each line a cell lies on, before the table's
/// own border is suppressed on the edges it wins, and the outer half of the
/// widest line on each edge of the table, all on the sides of the state's
/// [`BorderFrame`]. The used border of a cell is half of each of its lines and
/// the table keeps the outer halves outside the cells, so every line is
/// centered on the grid line it separates, as browsers lay collapsed borders
/// out (CSS Tables 3 §"border-collapse").
#[derive(Debug)]
pub(super) struct CenteredMetrics {
    widths: Vec<Edges<LengthPercentage>>,
    seeds: Vec<(Edges<LengthPercentage>, Option<Sides<ComputedBorder>>)>,
    outer: Edges<f32>,
}

/// Where the sides of a table's grid lie on the page. A [`BorderState`] keeps
/// the sides of its cells in the frame of the grid: top is the block-start
/// side the first row lies on, bottom the block-end side, left the
/// inline-start side the first column lies on and right the inline-end side.
/// A `horizontal-tb` table whose columns run from left to right has the
/// physical sides; one whose columns run from right to left has left and
/// right swapped, and a vertical table lays its rows along the physical x
/// axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BorderFrame {
    block_start: CellBorderSide,
    inline_end: CellBorderSide,
    block_end: CellBorderSide,
    inline_start: CellBorderSide,
}

impl BorderFrame {
    /// The frame of a table in `writing_mode` whose columns run against the
    /// physical axis they lie on when `columns_backwards` is set.
    pub(super) fn new(writing_mode: WritingMode, columns_backwards: bool) -> Self {
        use CellBorderSide::{Bottom, Left, Right, Top};
        let (block_start, block_end, inline_start, inline_end) = match writing_mode {
            WritingMode::VerticalRl | WritingMode::SidewaysRl => (Right, Left, Top, Bottom),
            WritingMode::VerticalLr | WritingMode::SidewaysLr => (Left, Right, Top, Bottom),
            _ => (Top, Bottom, Left, Right),
        };
        let (inline_start, inline_end) = if columns_backwards {
            (inline_end, inline_start)
        } else {
            (inline_start, inline_end)
        };
        Self {
            block_start,
            inline_end,
            block_end,
            inline_start,
        }
    }

    /// The frame of a `horizontal-tb` table whose columns run from left to
    /// right, which keeps the physical sides.
    #[cfg(test)]
    pub(super) fn physical() -> Self {
        Self::new(WritingMode::HorizontalTb, false)
    }

    /// The physical side that the side `side` of the frame lies on.
    pub(super) fn physical_side(self, side: CellBorderSide) -> CellBorderSide {
        match side {
            CellBorderSide::Top => self.block_start,
            CellBorderSide::Right => self.inline_end,
            CellBorderSide::Bottom => self.block_end,
            CellBorderSide::Left => self.inline_start,
        }
    }

    /// Whether the rows of the frame run down the physical y axis.
    pub(super) fn is_horizontal(self) -> bool {
        matches!(self.block_start, CellBorderSide::Top)
    }

    /// `sides`, given on the physical sides, on the sides of the frame.
    pub(super) fn sides<T: Copy>(self, sides: Sides<T>) -> Sides<T> {
        let at = |side| *side_of(&sides, self.physical_side(side));
        Sides {
            top: at(CellBorderSide::Top),
            right: at(CellBorderSide::Right),
            bottom: at(CellBorderSide::Bottom),
            left: at(CellBorderSide::Left),
        }
    }

    /// `sides`, given on the sides of the frame, on the physical sides.
    pub(super) fn physical_sides<T: Copy>(self, sides: Sides<T>) -> Sides<T> {
        let mut out = sides;
        for side in ALL_SIDES {
            *side_of_mut(&mut out, self.physical_side(side)) = *side_of(&sides, side);
        }
        out
    }

    /// `edges`, given on the physical sides, on the sides of the frame.
    pub(super) fn edges<T: Copy>(self, edges: Edges<T>) -> Edges<T> {
        sides_to_edges(self.sides(edges_to_sides(edges)))
    }

    /// `edges`, given on the sides of the frame, on the physical sides.
    pub(super) fn physical_edges<T: Copy>(self, edges: Edges<T>) -> Edges<T> {
        sides_to_edges(self.physical_sides(edges_to_sides(edges)))
    }
}

const ALL_SIDES: [CellBorderSide; 4] = [
    CellBorderSide::Top,
    CellBorderSide::Right,
    CellBorderSide::Bottom,
    CellBorderSide::Left,
];

fn edges_to_sides<T: Copy>(edges: Edges<T>) -> Sides<T> {
    Sides {
        top: edges.top,
        right: edges.right,
        bottom: edges.bottom,
        left: edges.left,
    }
}

fn sides_to_edges<T: Copy>(sides: Sides<T>) -> Edges<T> {
    Edges {
        top: sides.top,
        right: sides.right,
        bottom: sides.bottom,
        left: sides.left,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct CellBorderState {
    pub(super) node_id: usize,
    pub(super) widths: Edges<LengthPercentage>,
    pub(super) paint: Option<Sides<ComputedBorder>>,
    authored: Option<Sides<ComputedBorder>>,
    /// The table order of the box each side's border comes from, which
    /// decides between equal lines where they meet.
    pub(super) origins: Sides<u32>,
    /// Which side paints each corner, once the junctions are resolved.
    pub(super) corners: Option<CollapsedCorners>,
    /// The sides whose line the table paints: the cell keeps the table's
    /// border there to weigh it at the junctions, but does not paint it.
    table_sides: Sides<bool>,
}

#[derive(Clone, Debug)]
pub(super) struct BorderState {
    pub(super) cells: Vec<CellBorderState>,
    pub(super) rows: Vec<(usize, Option<Sides<ComputedBorder>>)>,
    slots: HashMap<usize, usize>,
    row_slots: HashMap<usize, usize>,
    row_widths: HashMap<usize, Edges<LengthPercentage>>,
    /// The table order of each row and row group, as [`Self::origin_of`]
    /// gives it for a cell.
    part_origins: HashMap<usize, u32>,
    centered: Option<Rc<CenteredMetrics>>,
    /// The sides the state keeps the borders on, so that the first column of
    /// every table is resolved on its left and the first row on its top.
    /// [`Self::physical_paint`] and [`Self::entries`] turn the sides around
    /// again for the boxes.
    frame: BorderFrame,
}

impl BorderState {
    pub(super) fn authored(doc: &LayoutSession<'_>, grid: &TableGrid, frame: BorderFrame) -> Self {
        let cells: Vec<_> = grid
            .cells
            .iter()
            .map(|cell| {
                let mut state = Self::authored_cell(doc, cell.node_id, frame);
                state.origins = Sides::all(Self::origin_of(grid, cell.row, Some(cell.col_start)));
                state
            })
            .collect();
        let slots = cells
            .iter()
            .enumerate()
            .map(|(slot, cell)| (cell.node_id, slot))
            .collect();
        // Anonymous rows alias their first cell; that cell owns its paint.
        // The row groups around the rows follow them: their borders, too,
        // resolve into the cells and are not painted by the group.
        let mut rows: Vec<_> = grid
            .rows
            .iter()
            .copied()
            .filter(|&row| {
                doc.ifc_layout_node(row)
                    .is_some_and(|node| node.display() == DisplayValue::TableRow)
            })
            .map(|row| (row, None))
            .collect();
        let mut part_origins = HashMap::default();
        for (index, &row) in grid.rows.iter().enumerate() {
            let origin = Self::origin_of(grid, u16::try_from(index).unwrap_or(u16::MAX), None);
            part_origins.entry(row).or_insert(origin | ROW_ORIGIN);
            if let Some(group) = row_group_of(doc, row)
                && !part_origins.contains_key(&group)
            {
                part_origins.insert(group, origin | ROW_GROUP_ORIGIN);
                rows.push((group, None));
            }
        }
        let row_slots = rows
            .iter()
            .enumerate()
            .map(|(slot, &(row, _))| (row, slot))
            .collect();
        let row_widths = rows
            .iter()
            .map(|&(row, _)| (row, frame.edges(doc.table_style(row).border())))
            .collect();
        Self {
            cells,
            slots,
            rows,
            row_slots,
            row_widths,
            part_origins,
            centered: None,
            frame,
        }
    }

    fn authored_cell(
        doc: &LayoutSession<'_>,
        node_id: usize,
        frame: BorderFrame,
    ) -> CellBorderState {
        let node = doc
            .ifc_layout_node(node_id)
            .expect("table cell layout view");
        let widths = node.computed_border.as_ref().map_or_else(
            || doc.table_style(node_id).border(),
            |border| super::super::bridge::taffy_border_widths(border, &mut Vec::new()),
        );
        let (widths, authored) = (
            frame.edges(widths),
            node.computed_border.map(|border| frame.sides(border)),
        );
        CellBorderState {
            node_id,
            widths,
            paint: None,
            authored,
            origins: Sides::all(0),
            corners: None,
            table_sides: Sides::all(false),
        }
    }

    /// The order in the table of a box that starts at `row`, and at `col`
    /// for a cell: a row comes just before its first cell. The kind of box
    /// is added on top by the caller, and outranks this order.
    fn origin_of(grid: &TableGrid, row: u16, col: Option<u16>) -> u32 {
        let stride = u32::from(grid.n_cols) + 1;
        (u32::from(row) + 1)
            .saturating_mul(stride)
            .saturating_add(col.map_or(0, |col| u32::from(col) + 1))
            .min(ORIGIN_ORDER_MASK)
    }

    /// The sides the state keeps the borders on.
    pub(super) fn frame(&self) -> BorderFrame {
        self.frame
    }

    /// The sides `paint` of this state as the box paints them.
    pub(super) fn physical_paint(
        &self,
        paint: Option<Sides<ComputedBorder>>,
    ) -> Option<Sides<ComputedBorder>> {
        paint.map(|paint| self.frame.physical_sides(paint))
    }

    /// The corners `corners` of this state as the box paints them. Only a
    /// horizontal table resolves its corners.
    pub(super) fn physical_corners(
        &self,
        corners: Option<CollapsedCorners>,
    ) -> Option<CollapsedCorners> {
        if self.frame.physical_side(CellBorderSide::Left) == CellBorderSide::Right {
            corners.map(CollapsedCorners::mirrored)
        } else {
            corners
        }
    }

    pub(super) fn cell(&self, node: usize) -> Option<&CellBorderState> {
        self.slots.get(&node).map(|&slot| &self.cells[slot])
    }

    /// Snapshot the full winners before the table's own border suppresses
    /// the sides of the edge cells it wins. The used widths are half of them;
    /// later paint resolution cannot change them.
    pub(super) fn centered_metrics_before_table_edges(
        &self,
        doc: &LayoutSession<'_>,
        grid: &TableGrid,
        table: usize,
        basis: Option<f32>,
    ) -> CenteredMetrics {
        let mut outer = Edges {
            top: 0.0f32,
            right: 0.0f32,
            bottom: 0.0f32,
            left: 0.0f32,
        };
        let mut touched = [false; 4];
        let widths = grid
            .cells
            .iter()
            .map(|cell| {
                let borders = self
                    .cell(cell.node_id)
                    .expect("centered metric cell exists")
                    .widths;
                let edge = |side, on_edge: bool, own_width| {
                    if !on_edge {
                        return own_width;
                    }
                    self.candidate(doc, cell.node_id, side)
                        .into_iter()
                        .chain(self.candidate(doc, table, side))
                        .reduce(collapsed_border_winner)
                        .map_or(own_width, |winner| winner.taffy_width)
                };
                let top = cell.row == 0;
                let bottom = usize::from(cell.row) + usize::from(cell.row_span) >= grid.rows.len();
                let left = cell.col_start == 0;
                let right = cell.col_start + cell.col_span >= grid.n_cols;
                let widths = Edges {
                    top: edge(CellBorderSide::Top, top, borders.top),
                    right: edge(CellBorderSide::Right, right, borders.right),
                    bottom: edge(CellBorderSide::Bottom, bottom, borders.bottom),
                    left: edge(CellBorderSide::Left, left, borders.left),
                };
                let [touched_top, touched_right, touched_bottom, touched_left] = &mut touched;
                for (on_edge, width, reach, touched) in [
                    (top, widths.top, &mut outer.top, touched_top),
                    (right, widths.right, &mut outer.right, touched_right),
                    (bottom, widths.bottom, &mut outer.bottom, touched_bottom),
                    (left, widths.left, &mut outer.left, touched_left),
                ] {
                    if on_edge {
                        *reach = reach.max(resolve_length(width, basis) / 2.0);
                        *touched = true;
                    }
                }
                widths
            })
            .collect();
        // An edge no cell lies on, beside columns or rows without cells,
        // carries only the table's own line, still centered on it.
        for (touched, side, reach) in [
            (touched[0], CellBorderSide::Top, &mut outer.top),
            (touched[1], CellBorderSide::Right, &mut outer.right),
            (touched[2], CellBorderSide::Bottom, &mut outer.bottom),
            (touched[3], CellBorderSide::Left, &mut outer.left),
        ] {
            if !touched && let Some(own) = self.candidate(doc, table, side) {
                *reach = resolve_length(own.taffy_width, basis) / 2.0;
            }
        }
        CenteredMetrics {
            widths,
            seeds: Vec::new(),
            outer,
        }
    }

    pub(super) fn install_centered_metrics(&mut self, mut metrics: CenteredMetrics) {
        metrics.seeds = self
            .cells
            .iter()
            .map(|cell| (cell.widths, cell.paint.or(cell.authored)))
            .collect();
        self.centered = Some(Rc::new(metrics));
    }

    /// The outer half of the widest line on each physical edge of the table,
    /// once the borders are centered on the grid lines.
    pub(super) fn centered_outer(&self) -> Option<Edges<f32>> {
        self.centered
            .as_ref()
            .map(|metrics| self.frame.physical_edges(metrics.outer))
    }

    pub(super) fn used_widths(&self, node: usize) -> Edges<LengthPercentage> {
        let slot = self.slots[&node];
        match &self.centered {
            Some(metrics) => metrics.widths[slot]
                .map(|width| LengthPercentage::length(resolve_length(width, None) / 2.0)),
            None => self.cells[slot].widths,
        }
    }

    pub(super) fn candidate(
        &self,
        doc: &LayoutSession<'_>,
        node: usize,
        side: CellBorderSide,
    ) -> Option<CollapsedBorderCandidate> {
        self.candidate_of(doc, node, side, true)
    }

    /// The authored border of a row, row group or other table part, even
    /// once its paint has been suppressed: a later resolution of the grid
    /// without its collapsed rows needs it again for the cells that then lie
    /// on the part's edge.
    pub(super) fn part_candidate(
        &self,
        doc: &LayoutSession<'_>,
        node: usize,
        side: CellBorderSide,
    ) -> Option<CollapsedBorderCandidate> {
        self.candidate_of(doc, node, side, false)
    }

    fn candidate_of(
        &self,
        doc: &LayoutSession<'_>,
        node: usize,
        side: CellBorderSide,
        with_paint: bool,
    ) -> Option<CollapsedBorderCandidate> {
        let (mut paint, widths, origin) = if let Some(cell) = self.cell(node) {
            (
                cell.paint.or(cell.authored)?,
                cell.widths,
                *side_of(&cell.origins, side),
            )
        } else if let Some(&slot) = self.row_slots.get(&node) {
            (
                self.rows[slot].1.filter(|_| with_paint).or_else(|| {
                    let authored = doc.ifc_layout_node(node)?.computed_border;
                    authored.map(|authored| self.frame.sides(authored))
                })?,
                *self.row_widths.get(&node)?,
                self.part_origins.get(&node).copied().unwrap_or(ROW_ORIGIN),
            )
        } else {
            return border_candidate(doc, node, self.frame.physical_side(side));
        };
        let width = match side {
            CellBorderSide::Top => widths.top,
            CellBorderSide::Right => widths.right,
            CellBorderSide::Bottom => widths.bottom,
            CellBorderSide::Left => widths.left,
        };
        Some(CollapsedBorderCandidate {
            border: *border_side(&mut paint, side),
            taffy_width: width,
            origin,
        })
    }

    /// Give `node`'s `side` the border `winner`, and the box it comes from.
    pub(super) fn take_side(
        &mut self,
        node: usize,
        side: CellBorderSide,
        winner: CollapsedBorderCandidate,
    ) {
        self.set_side(node, side, winner.border, winner.taffy_width);
        let cell = &mut self.cells[self.slots[&node]];
        *side_of_mut(&mut cell.origins, side) = winner.origin;
    }

    /// Give `node`'s `side` the table's own border `winner`, which the table
    /// paints along its whole edge.
    pub(super) fn take_table_side(
        &mut self,
        node: usize,
        side: CellBorderSide,
        winner: CollapsedBorderCandidate,
    ) {
        self.take_side(node, side, winner);
        let cell = &mut self.cells[self.slots[&node]];
        *side_of_mut(&mut cell.table_sides, side) = true;
    }

    /// The border `cell` paints, as the box paints it: without the lines
    /// the table paints for it.
    pub(super) fn published_paint(&self, cell: &CellBorderState) -> Option<Sides<ComputedBorder>> {
        let mut paint = cell.paint?;
        for side in [
            CellBorderSide::Top,
            CellBorderSide::Right,
            CellBorderSide::Bottom,
            CellBorderSide::Left,
        ] {
            // The line keeps its width, which places the strips that meet
            // it, and paints in no color.
            if *side_of(&cell.table_sides, side) {
                side_of_mut(&mut paint, side).color =
                    raikiri_style::property::BorderColor::Resolved(
                        raikiri_style::property::CssColor::TRANSPARENT,
                    );
            }
        }
        self.physical_paint(Some(paint))
    }

    /// Read the winning border and its origin for a grid cell.
    pub(super) fn painted_side(
        &self,
        index: usize,
        placement: &CellPlacement,
        side: CellBorderSide,
    ) -> Option<(ComputedBorder, u32)> {
        // Collapsing tracks can shift a cell's grid index. For repeated
        // placements, use the same occurrence as the node lookup.
        let cell = match self.cells.get(index) {
            Some(cell)
                if self.slots.len() == self.cells.len() && cell.node_id == placement.node_id =>
            {
                cell
            }
            _ => self.cell(placement.node_id)?,
        };
        let paint = cell.paint.or(cell.authored)?;
        Some((*side_of(&paint, side), *side_of(&cell.origins, side)))
    }

    /// Record which side paints each corner of `node`.
    pub(super) fn set_corners(&mut self, node: usize, corners: CollapsedCorners) {
        let slot = self.slots[&node];
        self.cells[slot].corners = Some(corners);
    }

    pub(super) fn set_side(
        &mut self,
        node: usize,
        side: CellBorderSide,
        border: ComputedBorder,
        width: LengthPercentage,
    ) {
        let cell = &mut self.cells[*self
            .slots
            .get(&node)
            .expect("resolved cell belongs to border state")];
        match side {
            CellBorderSide::Top => cell.widths.top = width,
            CellBorderSide::Right => cell.widths.right = width,
            CellBorderSide::Bottom => cell.widths.bottom = width,
            CellBorderSide::Left => cell.widths.left = width,
        }
        if let Some(authored) = cell.authored {
            *border_side(cell.paint.get_or_insert(authored), side) = border;
        }
    }

    pub(super) fn reset_authored(&mut self, doc: &LayoutSession<'_>, grid: &TableGrid) {
        for cell in &grid.cells {
            let slot = *self
                .slots
                .get(&cell.node_id)
                .expect("reset cell belongs to border state");
            self.cells[slot] = Self::authored_cell(doc, cell.node_id, self.frame);
            self.cells[slot].origins =
                Sides::all(Self::origin_of(grid, cell.row, Some(cell.col_start)));
            if let Some(metrics) = &self.centered {
                let (widths, paint) = metrics.seeds[slot];
                self.cells[slot].widths = widths;
                if self.cells[slot].authored.is_some() {
                    self.cells[slot].paint = paint;
                }
            }
        }
        for row in grid
            .rows
            .iter()
            .flat_map(|&row| [Some(row), row_group_of(doc, row)])
            .flatten()
        {
            if let Some(&slot) = self.row_slots.get(&row) {
                self.rows[slot].1 = None;
            }
        }
    }

    pub(super) fn suppress_row(&mut self, doc: &Document, row: usize) {
        if let Some(computed) = doc
            .ifc_layout_node(row)
            .and_then(|node| node.computed_border)
        {
            let slot = *self
                .row_slots
                .get(&row)
                .expect("resolved row belongs to border state");
            let suppressed = Sides {
                top: computed.top.without_line(),
                right: computed.right.without_line(),
                bottom: computed.bottom.without_line(),
                left: computed.left.without_line(),
            };
            self.rows[slot].1 = Some(self.frame.sides(suppressed));
        }
    }

    pub(super) fn entries(&self, doc: &LayoutSession<'_>) -> Vec<(BoxKey, O)> {
        let mut entries = Vec::with_capacity(self.cells.len() * 4);
        for cell in &self.cells {
            // Keep retained widths when there is no computed border. Only
            // the centered metrics can supply used edges then.
            if cell.authored.is_none() && self.centered.is_none() {
                continue;
            }
            let widths = self.frame.physical_edges(self.used_widths(cell.node_id));
            // Even identical overrides invalidate measured cell widths. Compare
            // the current physical edges, including outer overrides. A transposed
            // block can have a separate view that must receive the override.
            if doc.context.transposed_blocks.is_empty()
                && widths == doc.table_style(cell.node_id).border()
            {
                continue;
            }
            let key = doc
                .nodes
                .box_key(cell.node_id)
                .expect("border cell has a box key");
            for (property, width) in [
                (P::BorderTop, widths.top),
                (P::BorderRight, widths.right),
                (P::BorderBottom, widths.bottom),
                (P::BorderLeft, widths.left),
            ] {
                let px = super::super::resolve_length_percentage(width, None)
                    .expect("computed border widths are physical lengths");
                entries.push((
                    key,
                    O::length(property, L::Px(px), true).expect("physical collapsed border"),
                ));
            }
        }
        entries
    }

    #[cfg(test)]
    pub(super) fn retained(doc: &LayoutSession<'_>, grid: &TableGrid) -> Self {
        let mut state = Self::authored(doc, grid, BorderFrame::physical());
        for cell in &mut state.cells {
            cell.widths = doc.table_style(cell.node_id).border();
            cell.paint = doc.ifc_layout_node(cell.node_id).unwrap().collapsed_border;
        }
        for (row, paint) in &mut state.rows {
            *paint = doc.nodes[*row].collapsed_border;
        }
        state
    }
}

/// The value of `sides` on `side`.
fn side_of<T>(sides: &Sides<T>, side: CellBorderSide) -> &T {
    match side {
        CellBorderSide::Top => &sides.top,
        CellBorderSide::Right => &sides.right,
        CellBorderSide::Bottom => &sides.bottom,
        CellBorderSide::Left => &sides.left,
    }
}

/// The value of `sides` on `side`, to change.
fn side_of_mut<T>(sides: &mut Sides<T>, side: CellBorderSide) -> &mut T {
    match side {
        CellBorderSide::Top => &mut sides.top,
        CellBorderSide::Right => &mut sides.right,
        CellBorderSide::Bottom => &mut sides.bottom,
        CellBorderSide::Left => &mut sides.left,
    }
}
