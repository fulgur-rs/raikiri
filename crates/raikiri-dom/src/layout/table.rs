//! Native table layout — CSS Tables 3 auto + fixed layout, separate + collapse borders.
//!
//! Ported from `table layout design` (Blitz L3 column distribution) and adapted to
//! raikiri's `Document` arena + `DisplayValue`.
//!
//! Pipeline (per `docs/superpowers/specs/2026-07-10-taffy-table-layout-design.md`
//! and the table layout design):
//!
//! 1. Build `TableGrid` (rows, cells with col/row spans) via `build_table_grid`.
//! 2. Column sizing — `table-layout` branch:
//!    - `auto`: batch-measure each cell's min/max-content inline size with
//!      indefinite parent width, then pure column sizing
//!      (`resolve_column_widths` / `distribute_columns`) — no taffy recursion.
//!    - `fixed`: content is not measured; column widths come from the table
//!      width plus first-row specified widths
//!      (`resolve_fixed_column_widths`, CSS 2.1 §17.5.2.1).
//! 3. Batch-layout each row's cells with resolved column widths to determine row heights.
//! 4. Position each cell at (col-origin, row-origin) and write final layouts —
//!    Horizontal collapsed-border rows meet at the centers of their borders;
//!    cells use half-width block insets and paint the full line around the
//!    edge. The inline axis retains overlapping cell boxes.
//!
//! Scope limits (documented, not silent):
//! - Fixed layout reads cell widths/minimums from the first row and authored
//!   column constraints. An indefinite table width falls back to auto.
//! - Collapse resolves border conflicts between adjacent cells, rows, row
//!   groups, columns, and column groups using style, width, and top/left
//!   tie-breaking before intrinsic track sizing. Inline-axis half-border
//!   centering remains out of scope.
//! - The separate model applies horizontal and vertical `border-spacing`
//!   between cells and at the table edges; collapse ignores those gaps.
//! - Every caption receives native table placement: those above the grid stack
//!   in source order from the block start, and those below it stack in source
//!   order after the grid.
//! - Nested tables are depth-capped fail-closed (`MAX_TABLE_NESTING`).

use raikiri_layout_style::values::{
    BoxSizing, ContainingBlockClaims, Dimension, Direction, ExpandedDimension, Float,
    LengthPercentage, MaybeResolve, Overflow, Position, ResolveOrZero,
};
use raikiri_style::ComputedBorder;
use raikiri_style::property::{
    BorderCollapseValue, BorderStyle, CaptionSideValue, DisplayValue, PositionValue, Sides,
    TableLayoutValue, VerticalAlign, WritingMode,
};

use crate::document::Document;
use crate::document::ancestors::{AncestorCursor, ParentRelation};
use crate::layout::context::LayoutSession;
use crate::layout::dispatch::content_limits::ContentLimits;
use crate::layout::ifc::boxes::max_height_cap;
use crate::layout::protocol::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, LayoutInput, LayoutOutput, NodeId,
    OofCandidate, OofCandidates, OofPosition, OofPositioningArea, RequestedAxis, RunMode,
    SizingMode,
};
use crate::layout::style_views::ReadRole;
use crate::node::FormattingContext;
use raikiri_layout_geometry::{BoxLayout, Edges, Line, Point, Size};
use raikiri_layout_style::LayoutStyleView;

pub(crate) mod anonymous;
mod border_scopes;
mod border_state;
mod boundaries;
pub(super) mod cache;
use border_state::{BorderFrame, BorderState};
pub(super) use cache::publish_centered_table_borders;
mod cell_index;
pub(crate) mod headers;
pub(crate) mod row_moves;
mod rowspan;
mod spanned_rows;
mod vertical_columns;
mod vertical_rows;
use cell_index::CellIndex;
use vertical_rows::{RowTrackView, VerticalRows, natural_widths as vertical_row_widths};

// ---------------------------------------------------------------------------
// Depth cap — fail-closed for nested tables.
// ---------------------------------------------------------------------------

#[cfg(test)]
thread_local! {
    pub(super) static GRID_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static BORDER_RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Rows whose parts `position_source_table_parts` listed for a cell.
    pub(super) static PART_ROW_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const MAX_TABLE_NESTING: u32 = 8;

thread_local! {
    static TABLE_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn depth_enter() -> Option<u32> {
    let mut overflow = false;
    let prev = TABLE_DEPTH.with(|c| {
        let v = c.get();
        if v >= MAX_TABLE_NESTING {
            overflow = true;
            v
        } else {
            c.set(v + 1);
            v
        }
    });
    if overflow { None } else { Some(prev) }
}

fn depth_exit() {
    TABLE_DEPTH.with(|c| {
        let v = c.get();
        if v > 0 {
            c.set(v - 1);
        }
    });
}

// ---------------------------------------------------------------------------
// Transient grid
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct TableGrid {
    n_cols: u16,
    rows: Vec<usize>, // node ids
    cells: Vec<CellPlacement>,
    /// Authored sizing of `<col>` elements in grid order (CSS 2.1 §17.5.2:
    /// `col` widths constrain columns even with no cells in them).
    /// `span` attributes are expanded (one entry per spanned column).
    col_widths: Vec<ColSizing>,
    /// The columns of the `<col>` and `<colgroup>` elements, in their order,
    /// that left the grid because no cell starts in them and nothing sizes
    /// them (see [`merged_columns`]); empty when the table keeps every
    /// column whatever its cells, as a fixed or vertical table does.
    merged_columns: Vec<bool>,
}

/// How the row pass aligned the content of a horizontal cell, which a vertical
/// table redoes once the cell takes the height of its own column.
#[derive(Debug, Clone, Copy)]
struct BlockAlignment {
    /// The height the cell had in the row pass.
    height: f32,
    /// The block size of its content, which the room around it is measured from.
    natural: f32,
    /// How far the alignment moved the content from the block-start side.
    shift: f32,
    /// Whether the pass laid the cell out at that height, which its content may
    /// depend on, and if so whether the height was definite for the cell and
    /// for the percentage heights of its children. `None` when it kept the
    /// lines of the row-height pass, which do not.
    laid_out_definite: Option<(bool, bool)>,
}

#[derive(Debug, Clone, Copy)]
struct CellPlacement {
    node_id: usize,
    row: u16,
    col_start: u16,
    col_span: u16,
    row_span: u16,
    specified_width: Dimension,
    percent_border_padding: f32,
    specified_min_width: Dimension,
    resolved: Option<BoxLayout>,
    natural_height: f32,
    /// The height the cell asks of its row: its laid-out height, or the height
    /// it states if that is more.
    measured_height: f32,
    /// How the row-height pass spread the room around the content of a
    /// horizontal cell, kept for a vertical table, whose cell takes the height
    /// of its own column afterwards.
    alignment: Option<BlockAlignment>,
    baseline: f32,
    /// Whether the cell has something in flow to take its baseline from: a
    /// line, or a box with height of its own. A baseline-aligned cell without
    /// one (an empty cell, even with an authored height or padding) takes no
    /// part in choosing the row's baseline, as in Chromium.
    baseline_from_flow: bool,
    /// The row-height pass's layout, kept when the final layout at the row
    /// height would only repeat it (see [`row_pass_is_final`]).
    row_pass: Option<RowPassLayout>,
}

/// What the final cell placement needs from a reusable row-height pass.
#[derive(Debug, Clone, Copy)]
struct RowPassLayout {
    width: f32,
    scrollable_overflow_rect: Edges<f32>,
}

// ---------------------------------------------------------------------------
// Public entry — called from `dispatch.rs` when `Node::display == Table`.
// ---------------------------------------------------------------------------

impl LayoutSession<'_> {
    /// A row measurement's percentage basis for a replaced descendant.
    /// Inline and contents wrappers preserve the cell's containing block;
    /// an intervening block or atomic inline establishes its own basis.
    pub(super) fn table_cell_replaced_height_basis(&self, idx: usize) -> Option<f32> {
        if self.context.table_cell_replaced_height_bases.is_empty()
            || !crate::paint_rules::is_replaced_element(self.document, idx)
        {
            return None;
        }
        for parent in self.document.ancestors(idx) {
            if let Some((_, height)) = self
                .context
                .table_cell_replaced_height_bases
                .iter()
                .rev()
                .find(|(owner, _)| *owner == parent)
            {
                return Some(*height);
            }
            let node = &self.nodes[parent];
            if node.display() != DisplayValue::Contents
                && !node.flags.contains(crate::node::NodeFlags::IN_IFC_SUBTREE)
            {
                break;
            }
        }
        None
    }

    /// The style of a table box, row, column, caption, cell or cell child, on
    /// the physical axes the table algorithm works in.
    ///
    /// This reads the box's own values with the scoped overrides applied and
    /// never substitutes the transposed view that a vertical block frame gives
    /// block content. The table algorithm positions these boxes itself, so the
    /// neutral core query is the right role for every one of them.
    fn table_style(&self, idx: usize) -> LayoutStyleView<'_> {
        self.query_style(idx, ReadRole::CoreContainer)
    }
}

/// The authored width and minimum width of a cell: what column sizing reads.
fn cell_specified_widths(doc: &LayoutSession<'_>, cell: usize) -> (Dimension, Dimension) {
    let style = doc.table_style(cell);
    (style.size().width, style.min_size().width.into())
}

fn table_writing_mode(doc: &Document, table_idx: usize) -> WritingMode {
    doc.nodes[doc.ifc_source_owner(table_idx)].used_writing_mode
}

/// Whether the columns of `table` run against the physical axis they lie on.
/// Columns follow the inline direction of the table: from right to left with
/// `direction: rtl`, and in a vertical table from bottom to top (`rtl`, or
/// `sideways-lr` which runs its inline axis upwards).
fn columns_run_backwards(doc: &LayoutSession<'_>, table_idx: usize) -> bool {
    let rtl = doc.table_style(table_idx).direction() == Direction::Rtl;
    rtl != (table_writing_mode(doc, table_idx) == WritingMode::SidewaysLr)
}

/// The `table-caption` boxes of `table` in source order, looking through the
/// `display: contents` children whose own children take their place.
fn table_captions(doc: &Document, table: usize) -> Vec<usize> {
    doc.children_through_contents(table)
        .into_iter()
        .filter(|&id| doc.nodes[id].display() == DisplayValue::TableCaption)
        .collect()
}

/// Whether the caption `caption` takes up room around the grid; an absolutely
/// positioned one does not.
fn is_in_flow_caption(doc: &Document, caption: usize) -> bool {
    doc.nodes[caption].layout_position() != Position::Absolute
}

/// How far two edges of a vertical cell's content may be apart and still be the
/// same edge: layout units are 1/64px, so edges that differ are at least
/// 0.015px apart.
const SAME_EDGE_TOLERANCE: f32 = 0.01;

/// How far a flex column's height for a table item may be from the height the
/// item states and still count as that height: layout units are 1/64px.
const FLEXED_HEIGHT_TOLERANCE: f32 = 0.02;

/// Whether a caption of `table` takes up room around the grid; an absolutely
/// positioned one does not.
fn caption_in_flow(doc: &Document, table: usize) -> bool {
    doc.children_through_contents(table).into_iter().any(|id| {
        doc.nodes[id].display() == DisplayValue::TableCaption && is_in_flow_caption(doc, id)
    })
}

/// Whether the layout library places an absolutely positioned `table` by the
/// height of its whole wrapper box rather than by the `height` it states.
///
/// A stated `height` is that of the grid box, and a caption in flow comes on
/// top of it, so the wrapper is taller than the `height` and the library, which
/// cannot tell the captions' share, would place the box by the wrong extent
/// (a `bottom` inset anchors the grid's end instead of the captions'). The
/// style it reads leaves the `height` out (see
/// [`LayoutStyleView::with_hidden_table_height`]), so it measures the wrapper and
/// gives that height back as the known one, which the layout of the table
/// then splits into the captions' share and the grid's.
///
/// A numeric grid height with an in-flow caption is always measured, including
/// when both vertical insets are stated. A stretch height is always measured:
/// its wrapper room and intrinsic floor are resolved by the table itself,
/// even without a caption or with both insets specified.
pub(crate) fn wrapper_owns_height(doc: &LayoutSession<'_>, table: usize) -> bool {
    if doc.nodes[table].formatting_context != FormattingContext::Table
        || doc.nodes[table].layout_position() != Position::Absolute
        || table_writing_mode(doc, table).is_vertical()
    {
        return false;
    }
    // The table's own view answers on the physical axes of its horizontal
    // writing mode, wherever its containing block runs.
    let style = doc.table_style(table);
    // The table resolves stretch against the containing block and its own
    // intrinsic floor. Measure that result before the parent fixes its size,
    // including captionless tables and tables with both insets specified.
    let height = style.size().height.expand();
    matches!(height, ExpandedDimension::Stretch)
        || (matches!(
            height,
            ExpandedDimension::Length(_)
                | ExpandedDimension::Percent(_)
                | ExpandedDimension::Calc(_)
        ) && caption_in_flow(doc, table))
}

/// The height left for the grid box of a horizontal table when a flex or grid
/// parent assigns `wrapper_height` to the whole wrapper box: the captions above
/// and below the grid keep their own share. `captions` are the laid-out
/// captions.
fn grid_height_in_wrapper(doc: &Document, wrapper_height: f32, captions: &CaptionBoxes) -> f32 {
    let caption_height: f32 = captions
        .in_flow(doc)
        .map(|caption| caption.size.height)
        .sum();
    f32_max_compat(wrapper_height - caption_height, 0.0)
}

/// The block size the in-flow captions of the horizontal `table` take
/// around its grid when the table is `width` wide (its border box) in a
/// containing block `parent_height` tall, or `None` for a table with no
/// caption in flow or in a vertical writing mode.
pub(crate) fn in_flow_caption_height(
    doc: &mut LayoutSession<'_>,
    table: usize,
    width: f32,
    parent_height: Option<f32>,
) -> Option<f32> {
    if table_writing_mode(doc, table).is_vertical() || !caption_in_flow(doc, table) {
        return None;
    }
    let captions = layout_table_captions(doc, table, width, parent_height);
    Some(
        captions
            .in_flow(doc)
            .map(|caption| caption.size.height)
            .sum(),
    )
}

/// The `min-height` that bounds the grid box of a table, an item of a flex
/// column when `flex_column_item`: the container bounds the item, the whole
/// wrapper box, by the minimum, as Chromium does, so the grid has what the
/// captions leave of it. Any other minimum bounds the grid box itself.
fn min_h_outer_of_grid(
    doc: &Document,
    min_h_outer: Option<f32>,
    flex_column_item: bool,
    captions: &CaptionBoxes,
) -> Option<f32> {
    min_h_outer.map(|minimum| {
        if flex_column_item {
            grid_height_in_wrapper(doc, minimum, captions)
        } else {
            minimum
        }
    })
}

/// The widest min-content inline size among the captions of `table` that are in
/// flow, margins included: the table is at least as wide as each of them.
fn caption_minimum_inline_size(doc: &mut LayoutSession<'_>, table: usize, vertical: bool) -> f32 {
    let in_flow: Vec<usize> = table_captions(doc, table)
        .into_iter()
        .filter(|&caption| is_in_flow_caption(doc, caption))
        .collect();
    in_flow
        .into_iter()
        .map(|caption| single_caption_minimum_inline_size(doc, caption, vertical))
        .fold(0.0, f32::max)
}

fn single_caption_minimum_inline_size(
    doc: &mut LayoutSession<'_>,
    caption: usize,
    vertical: bool,
) -> f32 {
    let probe = |available_space| LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: if vertical {
            RequestedAxis::Vertical
        } else {
            RequestedAxis::Horizontal
        },
        known_dimensions: Size::NONE,
        parent_size: Size::NONE,
        available_space: Size {
            width: if vertical {
                AvailableSpace::MaxContent
            } else {
                available_space
            },
            height: if vertical {
                available_space
            } else {
                AvailableSpace::MaxContent
            },
        },
        known_dimensions_are_definite: Size {
            width: false,
            height: false,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let min_inputs = probe(AvailableSpace::MinContent);
    let max_inputs = probe(AvailableSpace::MaxContent);
    let minimum = doc.compute_child_layout(NodeId::from(caption), min_inputs);
    let maximum = doc.compute_child_layout(NodeId::from(caption), max_inputs);
    let limits = doc.nodes[caption].content_limits();
    let min_content = if vertical {
        minimum.size.height
    } else {
        minimum.size.width
    };
    let max_content = if vertical {
        maximum.size.height
    } else {
        maximum.size.width
    };
    let (min_limit, max_limit, available) = if vertical {
        (
            limits.min.height,
            limits.max.height,
            min_inputs.available_space.height,
        )
    } else {
        (
            limits.min.width,
            limits.max.width,
            min_inputs.available_space.width,
        )
    };
    let context = IntrinsicSizeContext {
        min_content,
        max_content,
        inputs: &min_inputs,
        available_space: available,
        horizontal: !vertical,
    };
    let (minimum, _) = constrain_intrinsic_sizes(doc, caption, min_limit, max_limit, context);
    let margins = doc.table_style(caption).margin();
    let (start, end) = if vertical {
        (margins.top, margins.bottom)
    } else {
        (margins.left, margins.right)
    };
    minimum
        + super::used_style_length_percentage_auto(start, 0.0).unwrap_or(0.0)
        + super::used_style_length_percentage_auto(end, 0.0).unwrap_or(0.0)
}

/// A caption laid out inside its table.
struct CaptionBox {
    id: usize,
    /// The outer size of the caption, margins included.
    size: Size<f32>,
    /// The candidates of the caption's out-of-flow descendants, in the
    /// caption's own coordinates.
    candidates: OofCandidates,
}

/// The captions of a table in source order. Those above the grid stack in
/// source order from the block start, and those below it stack in source order
/// from the grid's block end.
#[derive(Default)]
struct CaptionBoxes {
    boxes: Vec<CaptionBox>,
}

impl CaptionBoxes {
    /// The captions that take up room around the grid.
    fn in_flow<'c>(&'c self, doc: &Document) -> impl Iterator<Item = &'c CaptionBox> {
        self.boxes
            .iter()
            .filter(move |caption| is_in_flow_caption(doc, caption.id))
    }

    /// The widest outer width among the captions in flow.
    fn widest_in_flow(&self, doc: &Document) -> f32 {
        self.in_flow(doc)
            .map(|caption| caption.size.width)
            .fold(0.0, f32::max)
    }

    /// The out-of-flow candidates of every caption, in the coordinates of the
    /// table's wrapper box: each caption's own list moves by where the caption
    /// ended up, so this follows [`position_table_captions`].
    fn into_candidates(self, doc: &Document) -> OofCandidates {
        let mut all = OofCandidates::new();
        for mut caption in self.boxes {
            if !caption.candidates.is_empty() {
                caption
                    .candidates
                    .translate(doc.nodes[caption.id].layout.location);
            }
            all.append(&mut caption.candidates);
        }
        all
    }
}

/// Lay out every caption of `table_idx` against `parent_width` and, for a
/// vertical table, `parent_height`.
fn layout_table_captions(
    doc: &mut LayoutSession<'_>,
    table_idx: usize,
    parent_width: f32,
    parent_height: Option<f32>,
) -> CaptionBoxes {
    CaptionBoxes {
        boxes: table_captions(doc, table_idx)
            .into_iter()
            .map(|caption| {
                layout_table_caption(doc, table_idx, caption, parent_width, parent_height)
            })
            .collect(),
    }
}

fn layout_table_caption(
    doc: &mut LayoutSession<'_>,
    table_idx: usize,
    caption_id: usize,
    parent_width: f32,
    parent_height: Option<f32>,
) -> CaptionBox {
    let (size, margin, padding, border) = {
        let style = doc.table_style(caption_id);
        (
            style.size(),
            style.margin(),
            style.padding(),
            style.border(),
        )
    };
    // Let block layout apply authored sizes in their box-sizing domain.
    let vertical = table_writing_mode(doc, table_idx).is_vertical();
    let inline_basis = if vertical {
        parent_height.unwrap_or(0.0)
    } else {
        parent_width
    };
    let known_width = if !vertical && size.width.is_auto() {
        let left =
            super::used_style_length_percentage_auto(margin.left, parent_width).unwrap_or(0.0);
        let right =
            super::used_style_length_percentage_auto(margin.right, parent_width).unwrap_or(0.0);
        Some((parent_width - left - right).max(0.0))
    } else {
        None
    };
    let known_height = if vertical && size.height.is_auto() {
        parent_height.map(|height| {
            let top =
                super::used_style_length_percentage_auto(margin.top, inline_basis).unwrap_or(0.0);
            let bottom = super::used_style_length_percentage_auto(margin.bottom, inline_basis)
                .unwrap_or(0.0);
            (height - top - bottom).max(0.0)
        })
    } else {
        None
    };
    let output = doc.compute_child_layout(
        NodeId::from(caption_id),
        LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size {
                width: known_width,
                height: known_height,
            },
            parent_size: Size {
                width: Some(parent_width),
                height: parent_height,
            },
            available_space: Size {
                width: AvailableSpace::Definite(parent_width.max(0.0)),
                height: parent_height
                    .map(AvailableSpace::Definite)
                    .unwrap_or(AvailableSpace::MaxContent),
            },
            known_dimensions_are_definite: Size {
                width: known_width.is_some(),
                height: known_height.is_some(),
            },
            vertical_margins_are_collapsible: Line::FALSE,
        },
    );
    let mut margin_left =
        super::used_style_length_percentage_auto(margin.left, inline_basis).unwrap_or(0.0);
    let mut margin_top =
        super::used_style_length_percentage_auto(margin.top, inline_basis).unwrap_or(0.0);
    let mut margin_right =
        super::used_style_length_percentage_auto(margin.right, inline_basis).unwrap_or(0.0);
    let mut margin_bottom =
        super::used_style_length_percentage_auto(margin.bottom, inline_basis).unwrap_or(0.0);
    let (start, end, start_auto, end_auto, available) = if vertical {
        (
            &mut margin_top,
            &mut margin_bottom,
            margin.top.is_auto(),
            margin.bottom.is_auto(),
            parent_height.unwrap_or(output.size.height) - output.size.height,
        )
    } else {
        (
            &mut margin_left,
            &mut margin_right,
            margin.left.is_auto(),
            margin.right.is_auto(),
            parent_width - output.size.width,
        )
    };
    let remaining = (available - *start - *end).max(0.0);
    match (start_auto, end_auto) {
        (true, true) => {
            *start = remaining / 2.0;
            *end = remaining / 2.0;
        }
        (true, false) => *start = remaining,
        (false, true) => *end = remaining,
        (false, false) => {}
    }
    let layout = BoxLayout {
        order: 0,
        location: Point {
            x: margin_left,
            y: margin_top,
        },
        size: output.size,
        scrollable_overflow_rect: output.scrollable_overflow_rect,
        scrollbar_size: Size::ZERO,
        padding: padding.resolve_or_zero(Some(parent_width)),
        border: border.resolve_or_zero(Some(parent_width)),
        margin: Edges {
            left: margin_left,
            right: margin_right,
            top: margin_top,
            bottom: margin_bottom,
        },
    };
    doc.store_layout(caption_id, &layout);
    CaptionBox {
        id: caption_id,
        size: Size {
            width: output.size.width + margin_left + margin_right,
            height: output.size.height + margin_top + margin_bottom,
        },
        candidates: output.oof_candidates,
    }
}

/// Place the captions around the grid and give the size of the wrapper box
/// that holds them all, together with the grid's origin in it.
///
/// The captions above the grid come first along the block axis in source
/// order, then the grid, then the captions below it in source order. A
/// vertical table runs that stack across: from the left edge, or from the right
/// edge in `vertical-rl`. A caption that is not in flow keeps the layout and
/// ink it was given, but takes no room.
fn position_table_captions(
    doc: &mut LayoutSession<'_>,
    table_idx: usize,
    grid_size: Size<f32>,
    captions: &CaptionBoxes,
    run_mode: RunMode,
) -> (Size<f32>, Point<f32>) {
    if captions.boxes.is_empty() {
        return (grid_size, Point::ZERO);
    }
    let mode = table_writing_mode(doc, table_idx);
    let vertical = mode.is_vertical();
    let right_to_left = matches!(mode, WritingMode::VerticalRl | WritingMode::SidewaysRl);
    // The extent of a box along the block axis of the stack.
    let extent = |size: Size<f32>| if vertical { size.width } else { size.height };
    let in_flow: Vec<&CaptionBox> = captions.in_flow(doc).collect();
    let (before, after): (Vec<&CaptionBox>, Vec<&CaptionBox>) = in_flow
        .iter()
        .copied()
        .partition(|caption| doc.nodes[caption.id].caption_side != CaptionSideValue::Bottom);
    // The stack in block order; `None` stands for the grid. A `vertical-rl`
    // table starts its block axis at the right edge, so the physical order
    // from the left edge is the reverse.
    let mut stack: Vec<Option<&CaptionBox>> = before
        .into_iter()
        .map(Some)
        .chain([None])
        .chain(after.into_iter().map(Some))
        .collect();
    if vertical && right_to_left {
        stack.reverse();
    }
    let mut cursor = 0.0;
    let mut grid_offset = 0.0;
    for entry in stack {
        let Some(caption) = entry else {
            grid_offset = cursor;
            cursor += extent(grid_size);
            continue;
        };
        let mut layout = doc.nodes[caption.id].layout;
        if vertical {
            layout.location.x += cursor;
        } else {
            layout.location.y += cursor;
        }
        doc.store_layout(caption.id, &layout);
        cursor += extent(caption.size);
    }
    let grid_origin = if vertical {
        Point {
            x: grid_offset,
            y: 0.0,
        }
    } else {
        Point {
            x: 0.0,
            y: grid_offset,
        }
    };
    if run_mode == RunMode::PerformLayout && !in_flow.is_empty() {
        doc.store_table_grid_box(table_idx, grid_origin, grid_size);
    }
    let caption_extent: f32 = in_flow.iter().map(|caption| extent(caption.size)).sum();
    (
        if vertical {
            Size {
                width: grid_size.width + caption_extent,
                height: in_flow
                    .iter()
                    .map(|caption| caption.size.height)
                    .fold(grid_size.height, f32::max),
            }
        } else {
            Size {
                width: in_flow
                    .iter()
                    .map(|caption| caption.size.width)
                    .fold(grid_size.width, f32::max),
                height: grid_size.height + caption_extent,
            }
        },
        grid_origin,
    )
}

pub fn compute_table_layout(
    doc: &mut LayoutSession<'_>,
    table_id: NodeId,
    inputs: LayoutInput,
) -> LayoutOutput {
    let result = compute_table_layout_checked(doc, table_id, inputs);
    // The widths are kept for the layout that follows a measure. Once a table
    // is laid out they have served, and a long table would hold many.
    if inputs.run_mode == RunMode::PerformLayout && TABLE_DEPTH.with(std::cell::Cell::get) == 0 {
        doc.context.cell_paragraph_widths = CellParagraphWidths::default();
    }
    match result {
        Ok(output) => output,
        Err(error) => {
            doc.context.table_layout_error = Some(error.to_string());
            LayoutOutput::from_outer_size(Size::ZERO)
        }
    }
}

fn compute_table_layout_checked(
    doc: &mut LayoutSession<'_>,
    table_id: NodeId,
    inputs: LayoutInput,
) -> Result<LayoutOutput, raikiri_traits::LayoutError> {
    // Depth cap: fail-closed as block fallback.
    let _depth_guard = match depth_enter() {
        Some(_prev) => DepthGuard,
        None => {
            // Exceeded nesting — render as block with available width, zero height fallback.
            // We still need to run block layout for children to avoid leaving them uninitialized?
            // For fail-closed, return outer size based on known_dimensions or zero.
            let w = inputs.known_dimensions.width.unwrap_or(0.0);
            let h = inputs.known_dimensions.height.unwrap_or(0.0);
            return Ok(LayoutOutput::from_outer_size(Size {
                width: w,
                height: h,
            }));
        }
    };

    let table_idx = usize::from(table_id);
    let width_only = inputs.run_mode == RunMode::ComputeSize
        && doc.context.table_width_probe == Some((table_idx, inputs));
    if inputs.run_mode == RunMode::PerformLayout {
        doc.nodes[table_idx].table_grid_box = None;
        doc.nodes[table_idx].table_first_baseline = None;
    }
    let absolute_table = doc.nodes[table_idx].layout_position() == Position::Absolute;
    let parent_is_flex_or_grid = doc
        .taffy_parent_of(table_idx)
        .is_some_and(|parent| doc.nodes[parent].formatting_context.is_flex_or_grid());
    // Whether the main axis of the flex container that holds the table runs
    // down the page (a column in a horizontal writing mode, a row in a
    // vertical one), or `None` where no flex container sizes the table as an
    // item.
    let flex_main_axis_vertical = doc
        .taffy_parent_of(table_idx)
        .filter(|_| !absolute_table)
        .filter(|&parent| doc.nodes[parent].formatting_context == FormattingContext::Flex)
        .map(|parent| {
            doc.physical_style(parent).flex_direction_is_row()
                == super::dispatch::used_writing_mode(doc, parent).is_vertical()
        });
    // A flex column is the one parent that sizes its item by a stated height
    // (a definite `flex-basis`, or else the `height`) before it flexes it.
    let flex_column_parent = flex_main_axis_vertical == Some(true);
    // The height a flex or grid parent assigns is that of the whole wrapper
    // box, caption included, except when a definite `flex-basis` sizes the
    // item along a column: like an authored height, it sizes the grid box
    // alone, with the captions on top of it, for as long as the container has
    // not grown or shrunk the item (see `item_is_flexed` below).
    let parent_assigns_wrapper_height = parent_is_flex_or_grid
        && !(flex_column_parent
            && matches!(
                doc.physical_style(table_idx).flex_basis().expand(),
                ExpandedDimension::Length(_)
                    | ExpandedDimension::Percent(_)
                    | ExpandedDimension::Calc(_)
            ));
    // The layout library measures the wrapper of such a table and gives that
    // height back, so a known height is the wrapper's even though the table
    // states one; the height it states is for the measure alone.
    let wrapper_measured_by_library = absolute_table && wrapper_owns_height(doc, table_idx);
    let grid = cache::table_grid(doc, table_idx)?;
    let table_layout = doc.nodes[table_idx].table_layout;
    let collapse = doc.nodes[table_idx].border_collapse == BorderCollapseValue::Collapse;
    let vertical_writing = table_writing_mode(doc, table_idx).is_vertical();
    let columns_backwards = columns_run_backwards(doc, table_idx);
    // A flex row sizes its table item along the table's inline axis by the
    // item's flex base size, the columns' own widths, and takes the width
    // keywords of the table for that size as well.
    let flex_row_item = flex_main_axis_vertical == Some(false) && !vertical_writing;
    let table_style = doc.table_style(table_idx);
    let used_padding = table_style.padding();
    let intrinsic_padding = table_style.intrinsic_table_padding();
    let used_pad = resolve_table_rect(&used_padding, inputs.parent_size);
    // Intrinsic width belongs to the table's own inline axis. The block
    // extent always uses the edges the containing block resolved for layout.
    let pad = if absolute_table && !vertical_writing && inputs.run_mode == RunMode::ComputeSize {
        let intrinsic = resolve_table_rect(&intrinsic_padding, inputs.parent_size);
        Edges {
            top: used_pad.top,
            bottom: used_pad.bottom,
            ..intrinsic
        }
    } else {
        used_pad
    };
    let table_border = resolve_table_rect(&table_style.border(), inputs.parent_size);
    let has_used_padding = used_padding != intrinsic_padding;
    let prepared = cache::prepared_borders(
        doc,
        table_idx,
        &grid,
        inputs.parent_size.width,
        table_border,
    );
    let layout = |doc: &mut LayoutSession<'_>| {
        let mut grid = grid;
        let mut oof_candidates = OofCandidates::new();
        let cache::PreparedBorders {
            collapsed_rows,
            collapsed_cols,
            columns_in_place,
            collapsed,
            ..
        } = prepared.as_ref();
        let columns_collapse = collapsed_cols.contains(&true);
        // CAPMIN constrains the grid's inline axis before its tracks are assigned;
        // growing only the wrapper would leave the cells and grid paint too small.
        let caption_inline_minimum = caption_minimum_inline_size(doc, table_idx, vertical_writing);
        let caption_minimum = if vertical_writing {
            0.0
        } else {
            caption_inline_minimum
        };

        // Known outer dimensions (from taffy's compute_root_layout known_dimensions or style.size)
        // The table's outer size caller may have imposed via `apply_page_content_box_to_body` / block layout.
        // For tables, style.size is already injected via bridge; inputs.known_dimensions carries it.
        // Also honour the node at table_idx's style.size if known_dimensions is None (similar to prototype).
        // taffy's Dimension::maybe_resolve not directly available; use helper below.
        // The ratio of a table item with a caption, whose height the table
        // owns (see `item_owns_height`), is the table's to apply as well: the
        // layout library would apply it to the whole wrapper box, where
        // Chromium applies it to the grid box with the caption on top.
        let height_owner = item_height_owner(doc, table_idx);
        let owns_height = height_owner.is_some();
        let caption_ratio = (!absolute_table && height_owner == Some(HeightOwner::Caption))
            .then(|| doc.table_style(table_idx).aspect_ratio())
            .flatten();
        // The size the table states, before the measure of a flex row item
        // sets its width aside and before its ratio gives it a height.
        let authored_size = doc.table_style(table_idx).size();
        let table_size = {
            let size = doc.table_style(table_idx).size();
            // The size of the content of a flex row item (the measure behind
            // its automatic minimum size, CSS Flexbox 1 §4.5) is that of its
            // columns, not the width it states: the flex algorithm weighs the
            // two against each other, so that a table can shrink under the
            // width it states, down to its columns. A keyword names a width
            // of the columns already, so only a length is set aside, and a
            // fixed table takes its columns from the width it states.
            if flex_row_item
                && inputs.sizing_mode == SizingMode::ContentSize
                && table_layout != TableLayoutValue::Fixed
                && matches!(size.width.expand(), ExpandedDimension::Length(_))
            {
                Size {
                    width: Dimension::auto(),
                    ..size
                }
            } else {
                size
            }
        };
        // Such a table that states no height has the one its ratio transfers
        // from the width it is given or states.
        //
        // A grid does not stretch an item with a ratio whose alignment is
        // `normal`: it aligns it to the start of its area (CSS Grid 1 §6.2),
        // so the height it is given is not the one the table takes. The
        // library cannot tell, as it does not read the ratio.
        let normal_grid_ratio_item = caption_ratio.is_some()
            && doc.taffy_parent_of(table_idx).is_some_and(|parent| {
                doc.nodes[parent].formatting_context == FormattingContext::Grid
                    && doc
                        .physical_style(table_idx)
                        .bridge_align_self()
                        .unwrap_or_else(|| doc.physical_style(parent).align_items())
                        .keyword
                        == raikiri_layout_style::values::AlignItemsKeyword::Normal
            });
        let table_size = match caption_ratio.filter(|_| {
            table_size.height.is_auto()
                && (inputs.known_dimensions.height.is_none() || normal_grid_ratio_item)
        }) {
            Some(ratio) => {
                let style = doc.table_style(table_idx);
                let lift_w = if style.box_sizing() == BoxSizing::ContentBox {
                    pad.left + pad.right + collapsed.outer_left + collapsed.outer_right
                } else {
                    0.0
                };
                // A width the table states is held within its limits, which
                // apply to the same box (CSS Sizing 3 §5.2).
                let outer_width = inputs.known_dimensions.width.or_else(|| {
                    let basis = inputs.parent_size.width;
                    let width = resolve_dimension(authored_size.width, basis)?;
                    let limit = |limit: raikiri_layout_style::values::LengthPercentageAuto| {
                        resolve_dimension(limit.into(), basis)
                    };
                    let width =
                        limit(style.max_size().width).map_or(width, |maximum| width.min(maximum));
                    let width =
                        limit(style.min_size().width).map_or(width, |minimum| width.max(minimum));
                    Some(width + lift_w)
                });
                let height = outer_width
                    .map(|width| (width - lift_w).max(0.0) / ratio)
                    .filter(|height| height.is_finite());
                Size {
                    height: height.map_or(table_size.height, Dimension::length),
                    ..table_size
                }
            }
            None => table_size,
        };
        let resolves_item_width = !table_size.width.is_auto() && item_owns_width(doc, table_idx);

        // The size of the content of a flex column item (the measure behind its
        // automatic minimum size, CSS Flexbox 1 §4.5) is that of its rows and
        // caption, not the height it states: the flex algorithm weighs the two
        // against each other, and a `flex-basis` or a lower container can take
        // the item under the height.
        let states_height = !(flex_column_parent && inputs.sizing_mode == SizingMode::ContentSize);
        // Keep the unclamped wrapper room separate from a numeric grid height.
        // In particular, a caption is removed before the grid's min/max limits.
        let stretch_room = if !vertical_writing
            && matches!(table_size.height.expand(), ExpandedDimension::Stretch)
            && (states_height || inputs.known_dimensions.height.is_some())
        {
            if absolute_table {
                inputs.parent_size.height.map(|height| {
                    let style = doc.table_style(table_idx);
                    let inset = style.inset();
                    let insets = super::used_style_length_percentage_auto(inset.top, height)
                        .unwrap_or(0.0)
                        + super::used_style_length_percentage_auto(inset.bottom, height)
                            .unwrap_or(0.0);
                    let margin = style.margin();
                    let basis = inputs.parent_size.width.unwrap_or(0.0);
                    let margins = super::used_style_length_percentage_auto(margin.top, basis)
                        .unwrap_or(0.0)
                        + super::used_style_length_percentage_auto(margin.bottom, basis)
                            .unwrap_or(0.0);
                    (height - insets.max(0.0) - margins).max(0.0)
                })
            } else {
                crate::layout::dispatch::content_limits::stretch_fit_height(doc, table_idx, &inputs)
            }
        } else {
            None
        };
        let stretch_wrapper_room =
            stretch_room.filter(|_| absolute_table || !parent_is_flex_or_grid);
        let effective_known = Size {
            width: inputs
                .known_dimensions
                .width
                .filter(|_| !resolves_item_width),
            height: inputs
                .known_dimensions
                .height
                .filter(|_| !(states_height && !table_size.height.is_auto() && owns_height))
                .or_else(|| {
                    states_height
                        .then(|| resolve_dimension(table_size.height, inputs.parent_size.height))
                        .flatten()
                        .or(stretch_room.filter(|_| owns_height))
                }),
        };

        let border_spacing = if collapse {
            (0.0, 0.0)
        } else {
            let spacing = doc.nodes[table_idx].border_spacing;
            let inline = spacing.horizontal.0.max(0.0);
            let block = spacing.vertical.0.max(0.0);
            // The authored pair follows the inline and block axes. The
            // layout pass below consumes physical horizontal/vertical gaps.
            if vertical_writing {
                (block, inline)
            } else {
                (inline, block)
            }
        };

        let padding_border_size = Size {
            width: pad.left + pad.right + collapsed.outer_left + collapsed.outer_right,
            height: pad.top + pad.bottom + collapsed.outer_top + collapsed.outer_bottom,
        };

        // min/max authored values + box-sizing (CSS Sizing 3 §3.3/§4/§5, WPT
        // min-height-table-*, min-max-size-table-content-box). Percentages
        // resolve against the parent (containing block); unresolvable/Auto
        // values are ignored. With `box-sizing: content-box` (the initial value, and the
        // content-box test's authored value) min/max apply to the content box;
        // with `border-box` they apply to the outer box. The engine clamps and
        // distributes in outer sizes below, so content-box values are lifted by
        // the padding+border extents. Lifting both the natural size and the max
        // by the same insets keeps the outer-box clamp's content floor
        // (`mx >= v`, csswg-drafts#5336 / Mozilla bug 1651530) in the same
        // domain. Inline track sizing applies its maximum separately; a
        // vertical table fits its physical height below. Min still wins over
        // max on direct conflict.
        let (authored_min, authored_max, box_sizing) = {
            let st = doc.table_style(table_idx);
            (st.min_size(), st.max_size(), st.box_sizing())
        };
        let specified_height = resolve_dimension(table_size.height, inputs.parent_size.height);
        let min_w = resolve_dimension(authored_min.width.into(), inputs.parent_size.width);
        let max_w = resolve_dimension(authored_max.width.into(), inputs.parent_size.width);
        let min_h = resolve_dimension(authored_min.height.into(), inputs.parent_size.height);
        let max_h = resolve_dimension(authored_max.height.into(), inputs.parent_size.height);
        let is_content_box = box_sizing == BoxSizing::ContentBox;
        let lift_w = if is_content_box {
            used_pad.left + used_pad.right + collapsed.outer_left + collapsed.outer_right
        } else {
            0.0
        };
        let lift_h = if is_content_box {
            padding_border_size.height
        } else {
            0.0
        };
        let min_w_outer = min_w.map(|m| m + lift_w);
        let max_w_outer = max_w.map(|m| m + lift_w);
        let min_h_outer = min_h.map(|m| m + lift_h);
        let max_h_outer = max_h.map(|m| m + lift_h);
        // Height is measured by the table, so an auto width's ratio transfer
        // belongs here too. It sizes the columns as well as the outer box,
        // using the preferred grid height before intrinsic content floors.
        // Keep numeric-height ratio transfer out of min-content probes;
        // otherwise it would incorrectly raise the tracks' and caption's floor.
        let owned_height_ratio_width = if (absolute_table || caption_ratio.is_some())
            && table_size.width.is_auto()
            && authored_size.width.is_auto()
        {
            stretch_room
                .or_else(|| {
                    ((wrapper_measured_by_library || caption_ratio.is_some())
                        && !matches!(inputs.available_space.width, AvailableSpace::MinContent))
                    .then(|| specified_height.map(|height| height + lift_h))
                    .flatten()
                })
                .zip(doc.table_style(table_idx).aspect_ratio())
                .map(|(room, ratio)| {
                    let capped = max_h_outer.map_or(room, |maximum| room.min(maximum));
                    let outer_height = min_h_outer
                        .map_or(capped, |minimum| capped.max(minimum))
                        .max(padding_border_size.height);
                    (outer_height - lift_h).max(0.0) * ratio
                })
                .filter(|width| width.is_finite())
        } else {
            None
        };
        // Inline tables do not receive a used width from their caller. Lift
        // the authored width into the same border-box domain and apply its
        // limits before distributing it among the fixed columns. Stretch
        // already names border-box room rather than a content-box width.
        // A grid stretches the item to its area, but the width the ratio
        // transfers from a height the table states is the one it keeps, as
        // the layout library would keep it for a table without a caption.
        let grid_parent = parent_is_flex_or_grid && flex_main_axis_vertical.is_none();
        let ratio_keeps_width = grid_parent
            && caption_ratio.is_some()
            && !authored_size.height.is_auto()
            && owned_height_ratio_width.is_some();
        let effective_known = Size {
            width: effective_known
                .width
                .filter(|_| !ratio_keeps_width)
                .or_else(|| {
                    let stated = if resolves_item_width
                        && matches!(table_size.width.expand(), ExpandedDimension::Stretch)
                    {
                        inputs
                            .parent_size
                            .width
                            .or(match inputs.available_space.width {
                                AvailableSpace::Definite(room) => Some(room),
                                _ => None,
                            })
                            .map(|room| {
                                crate::layout::dispatch::content_limits::stretch_fit_width(
                                    doc, table_idx, &inputs, room,
                                )
                            })
                    } else {
                        stated_table_width(table_size.width, &inputs)
                    };
                    stated.or(owned_height_ratio_width).map(|width| {
                        // Vertical tables resolve physical width separately from
                        // inline tracks, retaining their existing width basis.
                        if vertical_writing && !resolves_item_width {
                            return width;
                        }
                        let width =
                            if matches!(table_size.width.expand(), ExpandedDimension::Stretch) {
                                width
                            } else {
                                width + lift_w
                            };
                        let maximum = max_w_outer.filter(|maximum| {
                            min_w_outer.is_none_or(|minimum| minimum <= *maximum)
                        });
                        apply_wrapper_width_bounds(width, min_w_outer, maximum)
                            .max(padding_border_size.width)
                    })
                }),
            ..effective_known
        };
        // A flex column gives the item the height it states (see above) while
        // it has not grown or shrunk it, and that height is the grid box's
        // alone: the captions come around it. Once the container has moved
        // the item off that height, the height is the whole wrapper box's, as
        // for any other flex or grid item, and the grid box takes what the
        // captions leave. A `min-height` or `max-height` clamps the item the
        // same way, which is why it counts as flexing. (An item flexed to land
        // on the stated height cannot be told from one that was not.)
        //
        // A flex base size with the captions' height added (see
        // `caption_inclusive_bases`) is the whole wrapper box's already, so
        // a height the container gives such an item is the wrapper's too.
        let basis_includes_captions = inputs.known_dimensions.height.is_some()
            && doc.context.caption_inclusive_bases.contains(&table_idx);
        let item_is_flexed = basis_includes_captions
            || flex_column_parent
                && caption_in_flow(doc, table_idx)
                && inputs.known_dimensions.height.is_some_and(|known| {
                    resolve_dimension(
                        doc.physical_style(table_idx).flex_basis(),
                        inputs.parent_size.height,
                    )
                    .or(specified_height)
                    .is_some_and(|stated| {
                        (known - (stated + lift_h)).abs() > FLEXED_HEIGHT_TOLERANCE
                    })
                });
        // A flex or grid parent assigns the height of the whole wrapper box,
        // caption included, and so does the layout of an absolutely positioned
        // table, which measures the wrapper and lays the table out at that
        // size. An orthogonal block caller also returns a measured wrapper
        // height, rather than an authored grid height.
        let measured_wrapper_height = doc.context.table_wrapper_height_owner == Some(table_idx);
        let wrapper_height_is_assigned = parent_assigns_wrapper_height
            || absolute_table
            || item_is_flexed
            || measured_wrapper_height;
        // What is left of the flex and grid items is the item of a flex column
        // with a definite `flex-basis` that the container has left alone: the
        // height it is given is that of its grid box, as an authored `height`
        // is. (A `flex-basis` does not size an absolutely positioned table,
        // which is the wrapper's case above.)
        let parent_sizes_grid_alone = parent_is_flex_or_grid && !wrapper_height_is_assigned;
        let known_is_wrapper_height = (wrapper_measured_by_library
            && inputs.known_dimensions.height.is_some())
            || item_is_flexed
            || measured_wrapper_height;
        // Without a known height the stated one stands in for it. The library
        // would have reported it in the outer box-sizing domain and within the
        // limits (the minimum wins), and the grid below does not shrink to a
        // maximum that is under the height it is given.
        let resolves_item_height = states_height && specified_height.is_some() && owns_height;
        let effective_known =
            if (wrapper_measured_by_library && !known_is_wrapper_height) || resolves_item_height {
                Size {
                    height: effective_known.height.map(|stated| {
                        let outer =
                            max_h_outer.map_or(stated + lift_h, |max| (stated + lift_h).min(max));
                        min_h_outer.map_or(outer, |min| outer.max(min))
                    }),
                    ..effective_known
                }
            } else {
                effective_known
            };

        if grid.n_cols == 0 || grid.rows.is_empty() {
            // Empty tables shrink-wrap like the main path below: a specified
            // width wins; otherwise the container width is only a cap over the
            // padding/border extents (never stretch-to-fill).
            let specified_w =
                stated_table_width(table_size.width, &inputs).or(owned_height_ratio_width);
            // The outer width the table states: the width the caller resolved
            // or, without one, the stated length plus the padding and border
            // that a content-box table keeps outside it (a `stretch` room is
            // outer already). A `max-width` that took the resolved width below
            // the padding and border does not take the table below them. A
            // grid does not stretch the width a stated height transfers
            // through the ratio, as for a table with rows above.
            let stated_w = specified_w.map(|stated| {
                let is_length = resolve_dimension(table_size.width, inputs.parent_size.width)
                    .is_some()
                    || owned_height_ratio_width.is_some();
                let outer = if is_length { stated + lift_w } else { stated };
                f32_max_compat(
                    inputs
                        .known_dimensions
                        .width
                        .filter(|_| !ratio_keeps_width)
                        .unwrap_or(outer),
                    padding_border_size.width,
                )
            });
            // A flex/grid parent supplies the table item's used main size after
            // flexing/tracking. It must override the table's percentage width
            // (which is only the item's hypothetical basis); otherwise a
            // shrinking table item snaps back to its pre-flex percentage width.
            let mut width = if parent_is_flex_or_grid {
                stated_w
                    .or(inputs.known_dimensions.width)
                    .unwrap_or(padding_border_size.width)
            } else {
                stated_w.unwrap_or_else(|| {
                    let natural = padding_border_size.width;
                    match effective_known.width {
                        Some(container) => f32_max_compat(natural.min(container), 0.0),
                        None => natural,
                    }
                })
            };
            // The columns and rows of a table with cells are sized before
            // `min-*` and `max-*` apply to the table; an empty one has none, so
            // they apply to the width and height it would have taken.
            width =
                clamp_empty_table_size(width, padding_border_size.width, min_w_outer, max_w_outer);
            // A caption is at least as wide as its min-content size whatever
            // the table states, and a table with no cells is as wide as the
            // caption it holds (CSS Tables 3 §3, CAPMIN).
            width = width.max(caption_minimum);
            // The caption of a horizontal table needs only the width, so it is
            // laid out before the height: a flex or grid parent assigns the
            // height of the whole wrapper box, which the captions share.
            let mut early_captions = if vertical_writing {
                CaptionBoxes::default()
            } else {
                layout_table_captions(doc, table_idx, width, inputs.parent_size.height)
            };
            let min_h_outer =
                min_h_outer_of_grid(doc, min_h_outer, flex_column_parent, &early_captions);
            // A content-size measure of a flex column item has no height to
            // state: it reports the content, so the container can shrink the
            // item below its `height`.
            let stated_h = specified_height
                .filter(|_| {
                    !known_is_wrapper_height
                        && (states_height || inputs.known_dimensions.height.is_some())
                })
                .map(|stated| {
                    // The height a parent measured of an item that owns its
                    // height is the wrapper's, captions and all, and not one
                    // the grid box can take.
                    let known = inputs
                        .known_dimensions
                        .height
                        .filter(|_| !resolves_item_height);
                    f32_max_compat(known.unwrap_or(stated + lift_h), padding_border_size.height)
                });
            let mut height = stated_h.unwrap_or_else(|| {
                let known = effective_known
                    .height
                    .or(stretch_wrapper_room.filter(|_| absolute_table))
                    .map(|wrapper_height| {
                        if wrapper_height_is_assigned && !vertical_writing {
                            grid_height_in_wrapper(doc, wrapper_height, &early_captions)
                        } else {
                            wrapper_height
                        }
                    });
                known.unwrap_or(0.0).max(padding_border_size.height)
            });
            height = clamp_empty_table_size(
                height,
                padding_border_size.height,
                min_h_outer,
                max_h_outer,
            );
            if vertical_writing {
                height = height.max(caption_inline_minimum);
            }
            let captions = if vertical_writing {
                layout_table_captions(doc, table_idx, width, Some(height))
            } else {
                std::mem::take(&mut early_captions)
            };
            if !vertical_writing {
                width = width.max(captions.widest_in_flow(doc));
            }
            let (wrapper_size, _) = position_table_captions(
                doc,
                table_idx,
                Size { width, height },
                &captions,
                inputs.run_mode,
            );
            let caption_candidates = captions.into_candidates(doc);
            // The caption of an anonymous table is a box of its parent, so it
            // moves with the table.
            clear_unplaced_anonymous_parts(doc, table_idx, std::iter::empty());
            doc.place_anonymous_table_parts(table_idx);
            return Ok(table_layout_output(
                doc,
                table_idx,
                wrapper_size,
                caption_candidates,
                inputs.run_mode,
            ));
        }

        // Overlap totals up front: tracks are sized in pre-overlap space
        // (origins net the overlaps out afterwards), so the avail/target the
        // distributors aim at must add the overlaps back — otherwise a stretched
        // table leaves an `overlap`-wide slack at its end edge. Separate model:
        // overlaps are zero.
        let overlap_w: f32 = collapsed.col_overlaps.iter().sum();
        let overlap_h: f32 = collapsed.row_overlaps.iter().sum();
        // Separated borders (CSS 2.2 §17.6.1): `border-spacing` sits between
        // adjoining cells and between the outer cells and the table's padding
        // edge, so n tracks take n + 1 gaps. The spacing belongs to the table's
        // content box, so it is part of the extents the tracks share but not of
        // `padding_border_size`. Collapse zeroes `border_spacing`.
        // Match Chromium and Blitz: empty-cells hides paint, not row geometry.
        // Each group keeps one closing gap, even if every row collapses.
        // Inside the group only visible rows are spaced apart. Put that gap
        // immediately before the next visible row, so collapsed row boxes
        // stay at the preceding row's bottom rather than below the gap.
        let groups = row_groups(doc, table_idx, &grid);
        let row_gaps = row_track_gaps(&groups, collapsed_rows, border_spacing.1);
        let specified_width = stated_table_width(table_size.width, &inputs);
        let fixed_columns_collapse = columns_collapse
            && table_layout == TableLayoutValue::Fixed
            && specified_width.is_some();
        let shown_columns = collapsed_cols
            .iter()
            .filter(|collapsed| !**collapsed)
            .count();
        let spacing = Size {
            // A definite fixed table retains both outer spacing sides even
            // when every column collapses.
            width: if shown_columns == 0 && fixed_columns_collapse {
                border_spacing.0 * 2.0
            } else if shown_columns == 0 {
                0.0
            } else {
                border_spacing.0 * (shown_columns as f32 + 1.0)
            },
            // The top gap and each group's closing gap survive even when
            // every row collapses.
            height: border_spacing.1 + row_gaps.iter().sum::<f32>(),
        };
        let distrib_insets = Size {
            width: padding_border_size.width - overlap_w + spacing.width,
            height: padding_border_size.height - overlap_h + spacing.height,
        };
        // A row that `visibility: collapse` removes still takes its share when
        // the table shares out the extra height of its own `height` or
        // `min-height`, with the spacing around it, and gives that share up
        // afterwards, so the table ends up lower than the height it states
        // (Chromium; CSS Tables 3 leaves it to the user agent). The rows share
        // a height that `height: stretch` or a flex or grid parent gives the
        // table in the same way, and the box keeps that height. A height that
        // only fragmentation imposes is left out, and so is a vertical table,
        // which shares along its columns instead: both keep the collapsed rows
        // out of the sharing as before.
        let collapsed_rows_share = !vertical_writing
            && collapsed_rows.iter().any(|collapsed| *collapsed)
            && (specified_height.is_some()
                || min_h_outer.is_some()
                || stretch_room.is_some()
                || parent_is_flex_or_grid);
        let sharing_hidden_rows: Vec<bool> = collapsed_rows
            .iter()
            .map(|&collapsed| collapsed && !collapsed_rows_share)
            .collect();
        let sharing_insets_height = if collapsed_rows_share {
            padding_border_size.height - overlap_h
                + border_spacing.1 * (grid.rows.len() as f32 + 1.0)
        } else {
            distrib_insets.height
        };

        // Specified (non-auto) table width, resolved against the containing
        // block. Auto-width tables shrink-wrap their content (CSS 2.1 §17.5.2.2)
        // and must NOT stretch to fill the containing block: `effective_known`
        // carries the container-imposed width (800 for top-level blocks), which
        // is a cap for auto tables, the target only for specified widths.
        // In fixed mode an unresolvable specified width (auto, or % of an
        // indefinite container) falls back to the auto algorithm below
        // (CSS 2.1 §17.5.2.1: a fixed-layout table with `width: auto` uses the
        // automatic layout algorithm; §17.5.2: such a table does not fill its
        // containing block).
        // Auto and fixed+auto columns use the specified width, or the used width
        // assigned by a flex/grid parent. Otherwise, with `known_dimensions.width = None` the
        // resolver takes its cap branch (preferred size capped by the definite
        // container, §17.5.2.2) instead of stretch-to-fill. A specified width
        // keeps the previous basis (`effective_known`, the taffy-resolved outer
        // width — subtracting insets recovers the content box).
        let wrapper_limits = doc.nodes[table_idx].content_limits();
        let (wrapper_minimum, wrapper_maximum, constrained_available_space) = if wrapper_limits
            .min
            .width
            .is_auto()
            && wrapper_limits.max.width.is_auto()
        {
            (None, None, inputs.available_space.width)
        } else {
            let fixed_intrinsic =
                table_layout == TableLayoutValue::Fixed && specified_width.is_some();
            let intrinsic_grid = if columns_collapse && !fixed_intrinsic && !vertical_writing {
                without_collapsed_columns(&grid, collapsed_cols, false)
            } else {
                grid.clone()
            };
            let intrinsic_inputs = LayoutInput {
                known_dimensions: Size {
                    width: None,
                    height: inputs.known_dimensions.height,
                },
                ..inputs
            };
            let measure_intrinsic_grid =
                |doc: &mut LayoutSession<'_>, available_space, through_containers: bool| {
                    if vertical_writing {
                        let probe = LayoutInput {
                            available_space: Size {
                                width: available_space,
                                height: intrinsic_inputs.available_space.height,
                            },
                            ..intrinsic_inputs
                        };
                        let cell_max = vertical_cell_widths(
                            doc,
                            &intrinsic_grid,
                            probe,
                            table_column_available_space(&probe, distrib_insets.width),
                            border_spacing.0,
                        );
                        let floors = stated_row_widths(doc, &intrinsic_grid);
                        let natural = vertical_row_widths(
                            &intrinsic_grid,
                            &cell_max,
                            border_spacing.0,
                            &floors,
                        );
                        let rows = VerticalRows::new(
                            natural,
                            &groups,
                            collapsed_rows,
                            border_spacing.0,
                            0.0,
                            &[],
                            &[],
                        );
                        return rows.outer_width(border_spacing.0) + padding_border_size.width;
                    }
                    if fixed_intrinsic {
                        let insets = pad.left
                            + pad.right
                            + columns_in_place.as_ref().map_or_else(
                                || collapsed.inline_border_width(),
                                |columns| columns.border_width,
                            )
                            + border_spacing.0 * (grid.n_cols as f32 + 1.0);
                        return fixed_intrinsic_width(
                            doc,
                            &intrinsic_grid,
                            border_spacing.0,
                            insets,
                            matches!(available_space, AvailableSpace::MaxContent),
                        );
                    }
                    let probe = LayoutInput {
                        available_space: Size {
                            width: available_space,
                            height: intrinsic_inputs.available_space.height,
                        },
                        ..intrinsic_inputs
                    };
                    resolve_column_widths(
                        doc,
                        &intrinsic_grid,
                        probe,
                        Size {
                            width: distrib_insets.width,
                            height: 0.0,
                        },
                        border_spacing.0,
                        // A `min-width` or `max-width` keyword stands for the
                        // width a box that shrinks to fit would give the table.
                        PercentWidening {
                            cap: None,
                            max_content_of: Some(table_idx),
                            through_containers,
                            room_widens: true,
                        },
                        vertical_writing,
                    )
                    .widths
                    .iter()
                    .sum::<f32>()
                        + distrib_insets.width
                };
            let grid_minimum = measured_in_place(doc, columns_in_place.as_ref(), |doc| {
                measure_intrinsic_grid(doc, AvailableSpace::MinContent, false)
            });
            let grid_maximum = measured_in_place(doc, columns_in_place.as_ref(), |doc| {
                measure_intrinsic_grid(doc, AvailableSpace::MaxContent, false)
            });
            let intrinsic_minimum = grid_minimum.max(caption_minimum);
            let intrinsic_maximum = grid_maximum.max(caption_minimum).max(intrinsic_minimum);
            // The max-content width that a `min-width` or `max-width` keyword
            // of the table stands for counts the widening wherever the table
            // is but in a flex row (see `PercentWidening::through_containers`),
            // when the table is laid out in a room. A query of the containers
            // above, answered by `intrinsic_maximum`, counts the columns' own
            // widths, and the keyword is held to that in it. A limit that is
            // a length does not name the max-content width at all.
            let names_max_content = |limit: Dimension| {
                matches!(
                    limit.expand(),
                    ExpandedDimension::MaxContent
                        | ExpandedDimension::FitContent
                        | ExpandedDimension::FitContentPx(_)
                        | ExpandedDimension::FitContentPercent(_)
                        | ExpandedDimension::FitContentCalc(_)
                )
            };
            let keyword_maximum = if flex_row_item
                || !(names_max_content(wrapper_limits.min.width)
                    || names_max_content(wrapper_limits.max.width))
                || !matches!(inputs.available_space.width, AvailableSpace::Definite(_))
                || max_content_counts_percentages(doc, table_idx)
            {
                intrinsic_maximum
            } else {
                let grid_maximum = measured_in_place(doc, columns_in_place.as_ref(), |doc| {
                    measure_intrinsic_grid(doc, AvailableSpace::MaxContent, true)
                });
                grid_maximum.max(caption_minimum).max(intrinsic_minimum)
            };
            let wrapper_context = IntrinsicSizeContext {
                min_content: intrinsic_minimum,
                max_content: keyword_maximum,
                inputs: &inputs,
                // The layout caller caps the available width at the authored
                // width. A wrapper's fit-content limit uses its containing
                // block's room instead of that already capped width.
                available_space: if fixed_intrinsic {
                    inputs
                        .parent_size
                        .width
                        .map_or(inputs.available_space.width, |width| {
                            let margin = doc.table_style(table_idx).margin();
                            let left = super::used_style_length_percentage_auto(margin.left, width)
                                .unwrap_or(0.0);
                            let right =
                                super::used_style_length_percentage_auto(margin.right, width)
                                    .unwrap_or(0.0);
                            AvailableSpace::Definite((width - left - right).max(0.0))
                        })
                } else {
                    inputs.available_space.width
                },
                horizontal: true,
            };
            let wrapper_minimum =
                resolve_intrinsic_limit(doc, table_idx, wrapper_limits.min.width, wrapper_context)
                    .map(|minimum| minimum.max(intrinsic_minimum));
            let authored_wrapper_maximum =
                resolve_intrinsic_limit(doc, table_idx, wrapper_limits.max.width, wrapper_context);
            let wrapper_maximum = authored_wrapper_maximum
                .map(|maximum| maximum.min(keyword_maximum).max(intrinsic_minimum));
            let wrapper_maximum = if wrapper_minimum
                .zip(authored_wrapper_maximum)
                .is_some_and(|(minimum, maximum)| minimum > maximum)
            {
                None
            } else {
                wrapper_maximum
            };
            let constrained_available_space = match inputs.available_space.width {
                AvailableSpace::MinContent => {
                    let target = apply_wrapper_width_bounds(
                        intrinsic_minimum,
                        wrapper_minimum,
                        wrapper_maximum,
                    );
                    if target != intrinsic_minimum {
                        AvailableSpace::Definite(target)
                    } else {
                        inputs.available_space.width
                    }
                }
                AvailableSpace::MaxContent => {
                    let target = apply_wrapper_width_bounds(
                        intrinsic_maximum,
                        wrapper_minimum,
                        wrapper_maximum,
                    );
                    if target != intrinsic_maximum {
                        AvailableSpace::Definite(target)
                    } else {
                        inputs.available_space.width
                    }
                }
                AvailableSpace::Definite(room) => {
                    let target = apply_wrapper_width_bounds(room, wrapper_minimum, wrapper_maximum);
                    if target != room {
                        AvailableSpace::Definite(target)
                    } else {
                        inputs.available_space.width
                    }
                }
            };
            (
                wrapper_minimum,
                wrapper_maximum,
                constrained_available_space,
            )
        };
        let assigned_wrapper_width =
            parent_is_flex_or_grid || (absolute_table && has_used_padding && !vertical_writing);
        let inputs_for_columns = LayoutInput {
            known_dimensions: Size {
                width: match (
                    specified_width.or(owned_height_ratio_width),
                    assigned_wrapper_width,
                ) {
                    (Some(_), _) | (_, true) => effective_known.width.map(|width| {
                        apply_wrapper_width_bounds(
                            width.max(caption_minimum),
                            wrapper_minimum,
                            wrapper_maximum,
                        )
                    }),
                    (None, false) => None,
                },
                height: effective_known.height,
            },
            available_space: Size {
                width: constrained_available_space,
                height: inputs.available_space.height,
            },
            ..inputs
        };
        // Auto-width tables (auto layout, and fixed+auto fallback per CSS 2.1
        // §17.5.2.1) size to content (shrink-wrap, §17.5.2.2); only a specified
        // width keeps the fill basis.
        let table_width_basis = if assigned_wrapper_width || owned_height_ratio_width.is_some() {
            // A parent can supply a measured wrapper width even when the
            // table's width is auto. Allocate it with the used padding instead
            // of shrink-wrapping again with the intrinsic edge basis.
            effective_known.width
        } else {
            match specified_width {
                Some(_) => effective_known.width,
                None => None,
            }
        };
        // A fixed layout table takes its columns from the width it states
        // alone, not from the content, so a `max-width` below that width
        // shrinks the columns with the table (CSS 2.1 section 17.5.2.1); the
        // automatic algorithm measures the content against the room instead.
        // The columns share the width the table comes to: the one its caller
        // assigned, which has the limits and the padding and border of a
        // content-box table in it, or else the one it states. A vertical
        // table keeps the width as stated.
        let column_basis_width = if table_layout == TableLayoutValue::Fixed && !vertical_writing {
            specified_width.map(|stated| table_width_basis.unwrap_or(stated))
        } else {
            specified_width.or(owned_height_ratio_width)
        };
        let pass = ColumnPass {
            vertical_writing,
            overlap_width: overlap_w,
            table_layout,
            specified_width: column_basis_width,
            caption_minimum,
            wrapper_minimum,
            wrapper_maximum,
            inputs: inputs_for_columns,
            border_spacing_x: border_spacing.0,
            // A vertical table takes its columns along the other axis, so
            // its percentages do not widen it.
            percent_width_limit: if vertical_writing {
                Some(0.0)
            } else {
                max_w_outer
            },
            // A table that states `width: max-content` is measured for that
            // very keyword, which stands for the columns' own widths.
            max_content_of: (!vertical_writing
                && !matches!(table_size.width.expand(), ExpandedDimension::MaxContent))
            .then_some(table_idx),
            // A flex row measures the `fit-content` width of its item as the
            // item's max-content width held to the room, which has no
            // widening in it.
            room_widens: !(flex_row_item
                && matches!(
                    table_size.width.expand(),
                    ExpandedDimension::FitContent
                        | ExpandedDimension::FitContentPx(_)
                        | ExpandedDimension::FitContentPercent(_)
                        | ExpandedDimension::FitContentCalc(_)
                )),
        };
        // A collapsed column leaves the table, but its cells still count toward
        // the row heights, which keep the widths the columns had before the
        // collapse ("col visibility:collapse doesn't change table height").
        let natural_insets_width = pad.left
            + pad.right
            + columns_in_place.as_ref().map_or_else(
                || collapsed.inline_border_width(),
                |columns| columns.border_width,
            )
            + border_spacing.0 * (grid.n_cols as f32 + 1.0);
        // Apply width floors before removing fixed columns. Redistributing
        // after collapse would give their share to the remaining columns.
        let minimum_table_width = [min_w_outer, wrapper_minimum, Some(caption_minimum)]
            .into_iter()
            .flatten()
            .reduce(f32::max);
        let grow_columns = |widths: &mut [f32], insets_width: f32, hidden: Option<&[bool]>| {
            if let Some(minimum) = minimum_table_width {
                distribute_extra(widths, hidden, f32_max_compat(minimum - insets_width, 0.0));
            }
        };
        let mut natural_sizing = columns_collapse.then(|| {
            let natural_pass = ColumnPass {
                overlap_width: columns_in_place
                    .as_ref()
                    .map_or(overlap_w, |columns| columns.overlap_width),
                ..pass
            };
            let mut sizing = measured_in_place(doc, columns_in_place.as_ref(), |doc| {
                resolve_table_columns(doc, &mut grid, &natural_pass, natural_insets_width)
            });
            grow_columns(&mut sizing.widths, natural_insets_width, None);
            sizing
        });
        // A vertical table sizes its columns along its height from the whole
        // grid (see `vertical_tracks` below), so the widths the natural pass
        // gave it serve, without the collapsed columns.
        let mut column_sizing = if fixed_columns_collapse || (columns_collapse && vertical_writing)
        {
            let natural = natural_sizing
                .as_ref()
                .expect("collapsed columns have their natural widths");
            ColumnSizing {
                widths: natural
                    .widths
                    .iter()
                    .zip(collapsed_cols)
                    .map(|(&width, &hidden)| if hidden { 0.0 } else { width })
                    .collect(),
                vertical_rows: None,
            }
        } else if columns_collapse {
            let mut remaining = without_collapsed_columns(&grid, collapsed_cols, false);
            let sizing = resolve_table_columns(doc, &mut remaining, &pass, distrib_insets.width);
            let mut widths = sizing.widths.into_iter();
            ColumnSizing {
                widths: collapsed_cols
                    .iter()
                    .map(|collapsed| {
                        if *collapsed {
                            0.0
                        } else {
                            widths.next().unwrap_or(0.0)
                        }
                    })
                    .collect(),
                vertical_rows: sizing.vertical_rows,
            }
        } else {
            let sizing = resolve_table_columns(doc, &mut grid, &pass, distrib_insets.width);
            // A table that shrinks to fit is held to its `max-width`, but not
            // below the min-content width of its columns, whatever room it is
            // measured in: the max-content width a parent adds to its own
            // intrinsic size, or the room of a line. The clamp on the used
            // width below leaves a table alone that the room made narrower
            // than its content, so the columns are shared out again in the
            // room the limit leaves, which they fill no further than their
            // min-content widths allow. A table that a caller sizes, or that
            // states a width, is cut to the limit by that width instead.
            let outer = sizing.widths.iter().sum::<f32>() - overlap_w
                + spacing.width
                + padding_border_size.width;
            let capped_room = max_w_outer.filter(|&maximum| {
                outer > maximum
                    && !vertical_writing
                    && specified_width.is_none()
                    && inputs.known_dimensions.width.is_none()
                    && !matches!(inputs.available_space.width, AvailableSpace::MinContent)
            });
            match capped_room {
                Some(maximum) => {
                    let capped = ColumnPass {
                        inputs: LayoutInput {
                            available_space: Size {
                                width: AvailableSpace::Definite(maximum),
                                height: pass.inputs.available_space.height,
                            },
                            ..pass.inputs
                        },
                        ..pass
                    };
                    resolve_table_columns(doc, &mut grid, &capped, distrib_insets.width)
                }
                None => sizing,
            }
        };
        if !fixed_columns_collapse {
            grow_columns(
                &mut column_sizing.widths,
                distrib_insets.width,
                columns_collapse.then_some(&collapsed_cols[..]),
            );
        }
        // A collapsed inline column retains its contribution to row sizing.
        let row_widths = natural_sizing
            .as_mut()
            .and_then(|sizing| sizing.vertical_rows.take())
            .or_else(|| column_sizing.vertical_rows.take());
        let column_widths = column_sizing.widths;

        // Settle physical width before natural heights: the captions wrap
        // at that width, and a
        // flex or grid parent's height has to give up the captions' share
        // before the rows can use the rest.
        // Content extents net of collapsed-line overlaps, plus the separated
        // spacing (one of the two is always zero).
        let content_width: f32 = column_widths.iter().sum::<f32>() - overlap_w + spacing.width;
        // Keep measured content as the floor of this outer-box clamp
        // (csswg-drafts#5336 / Mozilla bug 1651530). Inline track algorithms
        // apply their maximum separately: horizontal column sizing above and
        // vertical height fitting below. Min still wins over max on conflict.
        let clamp_min_max = |v: f32, mn: Option<f32>, mx: Option<f32>| -> f32 {
            let mut x = v;
            if let Some(mn) = mn {
                x = f32_max_compat(x, mn);
            }
            if let Some(mx) = mx
                && !(mn.is_some_and(|mn| mn > mx))
                && mx >= v
            {
                x = x.min(mx);
            }
            x
        };
        // Physical row widths are independent of the columns' inline tracks.
        let mut vertical_row_layout = None;
        let min_table_width = content_width + padding_border_size.width;
        // The extra width goes to the rows without a width of their own,
        // and the rows that state a percentage take theirs of it when the
        // table's width is definite (the rows of a table the way
        // `distribute_extra_to_groups` shares its height).
        let vertical_row_shares = vertical_writing.then(|| {
            let authored = authored_height_rows(doc, &grid, true);
            let percents =
                if specified_width.is_some() || min_w_outer.is_some() || parent_is_flex_or_grid {
                    percent_height_rows(doc, &grid, true)
                } else {
                    vec![None; grid.rows.len()]
                };
            let keeps_assigned_width = !absolute_table
                && !flex_column_parent
                && doc.taffy_parent_of(table_idx).is_some_and(|parent| {
                    doc.nodes[parent].formatting_context == FormattingContext::Flex
                });
            (authored, percents, keeps_assigned_width)
        });
        // The physical rows of a vertical table from the natural widths of
        // its rows, and the width of the table they make.
        let vertical_width = |natural: Vec<f32>| {
            let (authored, percents, keeps_assigned_width) = vertical_row_shares
                .as_ref()
                .expect("vertical tables share their rows");
            let full_spacing = border_spacing.0 * (natural.len() + 1) as f32;
            let minimum = natural.iter().sum::<f32>() + full_spacing + padding_border_size.width;
            let requested = effective_known
                .width
                .filter(|_| specified_width.is_some() || parent_is_flex_or_grid)
                .unwrap_or(minimum)
                .max(minimum);
            let outer = clamp_min_max(requested, min_w_outer, max_w_outer);
            let rows = VerticalRows::new(
                natural,
                &groups,
                collapsed_rows,
                border_spacing.0,
                (outer - padding_border_size.width - full_spacing).max(0.0),
                authored,
                percents,
            );
            let used = rows.outer_width(border_spacing.0) + padding_border_size.width;
            let width = if *keeps_assigned_width {
                outer.max(used)
            } else {
                used
            };
            (rows, width)
        };
        let mut vertical_natural_rows = Vec::new();
        let mut final_width = if vertical_writing {
            let natural = row_widths.expect("vertical column sizing measures physical rows");
            vertical_natural_rows.clone_from(&natural);
            let (rows, width) = vertical_width(natural);
            vertical_row_layout = Some(rows);
            width
        } else if fixed_columns_collapse {
            min_table_width
        } else {
            table_width_basis
                .map(|w| {
                    let width = apply_wrapper_width_bounds(w, wrapper_minimum, wrapper_maximum);
                    clamp_min_max(
                        f32_max_compat(width, min_table_width),
                        min_w_outer,
                        max_w_outer,
                    )
                })
                .unwrap_or_else(|| {
                    clamp_min_max(
                        f32_max_compat(
                            apply_wrapper_width_bounds(
                                content_width + padding_border_size.width,
                                wrapper_minimum,
                                wrapper_maximum,
                            ),
                            min_table_width,
                        ),
                        min_w_outer,
                        max_w_outer,
                    )
                })
        };
        // The caption of a horizontal table sits above or below the grid and
        // needs only the table's width. A vertical table's caption needs the
        // grid's height as well, so that one is laid out after the rows.
        let mut early_captions = if vertical_writing {
            CaptionBoxes::default()
        } else {
            layout_table_captions(doc, table_idx, final_width, inputs.parent_size.height)
        };
        // The width of a horizontal table is settled here: its rows and the
        // captions stacked above and below it add height alone.
        if width_only && !vertical_writing {
            let width = early_captions
                .in_flow(doc)
                .map(|caption| caption.size.width)
                .fold(final_width, f32::max);
            return Ok(LayoutOutput::from_outer_size(Size { width, height: 0.0 }));
        }
        let min_h_outer =
            min_h_outer_of_grid(doc, min_h_outer, flex_column_parent, &early_captions);
        // A flex or grid parent assigns the table the height of the whole
        // wrapper box, caption included, and the grid box takes what is left of
        // it; so does the layout of an absolutely positioned table. This does
        // not hold for an authored height, which sizes the grid box alone (the
        // wrapper is that much and the captions), unless the height is the
        // wrapper's that a flex column gave a table it grew or shrank.
        let stretch_grid_height = stretch_wrapper_room.map(|wrapper| {
            let grid_height = grid_height_in_wrapper(doc, wrapper, &early_captions);
            let capped = max_h_outer.map_or(grid_height, |maximum| {
                grid_height.min(maximum.max(padding_border_size.height))
            });
            min_h_outer.map_or(capped, |minimum| capped.max(minimum))
        });
        let assigned_grid_height = stretch_grid_height.or_else(|| {
            effective_known
                .height
                .filter(|_| {
                    wrapper_height_is_assigned
                        && !vertical_writing
                        && (specified_height.is_none() || known_is_wrapper_height)
                })
                .map(|wrapper_height| {
                    let grid_height = grid_height_in_wrapper(doc, wrapper_height, &early_captions);
                    // A grid or flex row that stretches the item cannot clamp
                    // it by a `max-height` it does not read (see
                    // `item_owns_height`), so the grid box keeps to it here.
                    match max_h_outer.filter(|_| owns_height) {
                        Some(maximum) => grid_height.min(maximum.max(padding_border_size.height)),
                        None => grid_height,
                    }
                })
        });

        // Row heights
        let height_widths = natural_sizing
            .as_ref()
            .map_or(column_widths.as_slice(), |sizing| sizing.widths.as_slice());
        let measurement_rows = vertical_row_layout.as_ref().map(VerticalRows::natural);
        let mut row_heights = measured_in_place(doc, columns_in_place.as_ref(), |doc| {
            resolve_row_heights(
                doc,
                &mut grid,
                height_widths,
                border_spacing,
                measurement_rows,
            )
        })?;
        if let Some(columns) = columns_in_place {
            columns.measure_changed_cells(doc, &mut grid, height_widths, border_spacing)?;
        }
        for (height, hidden) in row_heights.iter_mut().zip(&sharing_hidden_rows) {
            if *hidden {
                *height = 0.0;
            }
        }
        // An authored definite table height also establishes the containing block
        // for percentage-sized children of a single-row cell. Fragmentation can
        // impose a definite height on a single-row table without doing so; keep
        // that free space in the wrapper rather than manufacturing a cell
        // fragment in that case. A flex or grid parent is different: the height
        // it gives is the size the table ends up with (stretched, grown, or
        // from the basis), and the rows take what the table leaves them
        // whether there is one or several. A vertical table is left out: its
        // physical row tracks run across its width; its inline extent is
        // resolved from the column tracks below.
        let parent_sizes_rows = parent_is_flex_or_grid && !vertical_writing;
        let known_target = assigned_grid_height
            .or(effective_known.height)
            .filter(|_| {
                grid.rows.len() > 1
                    || specified_height.is_some()
                    || parent_sizes_rows
                    || stretch_room.is_some()
            })
            .map(|known_h| known_h - sharing_insets_height);
        // Extra min-height grows rows the same way as a definite height;
        // max-height only clamps the box (content overflows visibly). The outer
        // domain keeps content-box correct: `min_outer - distrib_insets` =
        // `min_content + overlap`, the track sum that yields `min_content`.
        let min_target = min_h_outer.map(|mn| mn - sharing_insets_height);
        // The taller of the two is shared once, so that the percentage heights
        // of rows resolve against the height the table ends up with. It is
        // kept as it is, without the zero floor the rows get, for the vertical
        // columns below.
        let target_room = [known_target, min_target]
            .into_iter()
            .flatten()
            .reduce(f32_max_compat);
        if let Some(target) = target_room.map(|room| f32_max_compat(room, 0.0)) {
            // The row groups share the extra first and the rows without an
            // authored height take their group's share, which keeps the
            // others as they are (see `distribute_extra_to_groups`).
            let authored = authored_height_rows(doc, &grid, false);
            // The percentages of rows resolve only in a table whose `height`
            // or `min-height` is authored: a height imposed from outside, which
            // may come from fragmentation, does not make it definite. They are
            // also left alone in vertical writing modes, which this pass does
            // not adjust.
            let percents = if !vertical_writing
                && (specified_height.is_some()
                    || min_h_outer.is_some()
                    || stretch_room.is_some()
                    || parent_sizes_rows)
            {
                percent_height_rows(doc, &grid, false)
            } else {
                vec![None; grid.rows.len()]
            };
            distribute_extra_to_groups(
                &mut row_heights,
                &sharing_hidden_rows,
                &authored,
                &percents,
                &groups,
                border_spacing.1,
                target,
            );
        }
        if collapsed_rows_share {
            for (height, collapsed) in row_heights.iter_mut().zip(collapsed_rows) {
                if *collapsed {
                    *height = 0.0;
                }
            }
        }
        if vertical_writing {
            // Vertical columns stack the same row track along the physical
            // inline axis. Share CAPMIN across those stacks after removing the
            // grid's own edges and the intervening inline spacing.
            let columns = grid.n_cols as f32;
            let edges = padding_border_size.height + border_spacing.1 * (columns + 1.0);
            let target = (caption_inline_minimum - edges).max(0.0) / columns;
            distribute_extra(&mut row_heights, Some(collapsed_rows), target);
        }

        let content_height: f32 = row_heights.iter().sum::<f32>() - overlap_h + spacing.height;
        // Vertical tables stack the columns along the physical height, so the
        // vertical spacing applies between and around those inline tracks.
        // Preferred heights grow proportionally, or shrink toward their true
        // inline minima when a definite height or maximum requires it.
        // A minimum height and the captions only floor the available room.
        // Columns that `visibility: collapse` removes take no room along the
        // physical height, nor the spacing next to them (CSS Tables 3,
        // "Visibility-collapse rendering"). They are sized with the others
        // first, so the cells spanning them, and a height or minimum height
        // the table states, share out over all the columns, and the collapsed
        // ones give up their share afterwards: the table ends up shorter than
        // the height it states, as its collapsed rows do across a horizontal
        // table, and its grid box stays as high as its caption asks, with room
        // below the columns (Chromium). The height of a grid area is shared
        // out over the columns that show only.
        // The heights `<col>` elements state, one per column, the inline
        // size of a column of a vertical table as `width` is of a horizontal
        // one; empty when none states one.
        let col_heights = if vertical_writing {
            column_heights(doc, table_idx, &grid)
        } else {
            Vec::new()
        };
        // The heights of all the columns, the collapsed ones included, at the
        // size they had before they collapsed.
        let mut uncollapsed_tracks = Vec::new();
        let vertical_tracks = if vertical_writing {
            let rows = vertical_row_layout
                .as_ref()
                .expect("vertical rows measured")
                .natural();
            // The row-height pass excludes vertical flex/grid items, but
            // their assigned inline extent still sizes the column tracks.
            let inline_target = if parent_is_flex_or_grid {
                assigned_grid_height
                    .or(effective_known.height)
                    .map(|height| height - sharing_insets_height)
            } else {
                known_target
            };
            let in_grid_area = doc.taffy_parent_of(table_idx).is_some_and(|parent| {
                doc.nodes[parent].formatting_context == FormattingContext::Grid
            });
            let any_stated_height = !col_heights.is_empty()
                || grid
                    .cells
                    .iter()
                    .any(|cell| vertical_columns::states_height(doc, cell));
            let preferred: Vec<VerticalCellHeights> = grid
                .cells
                .iter()
                .map(|cell| {
                    let width = rows.cell_width(cell);
                    let stated = vertical_columns::states_height(doc, cell);
                    let preferred = vertical_columns::preferred_height(doc, cell, width);
                    VerticalCellHeights {
                        preferred,
                        stated,
                        // Only a column that some cell or `<col>` sets the
                        // height of needs its cells' minima.
                        minimum: if !any_stated_height {
                            0.0
                        } else if table_writing_mode(doc, cell.node_id).is_vertical() {
                            vertical_columns::minimum_height(doc, cell.node_id, width)
                        } else {
                            // The height of a cell in a horizontal writing
                            // mode is its block size: it cannot take less.
                            preferred
                        },
                    }
                })
                .collect();
            let (mut tracks, mut set_columns) =
                vertical_column_tracks(&grid, border_spacing.1, &preferred, &col_heights);
            let shown_only = |tracks: &mut Vec<f32>| {
                if columns_collapse {
                    *tracks = std::mem::take(tracks)
                        .into_iter()
                        .zip(collapsed_cols)
                        .filter(|(_, collapsed)| !**collapsed)
                        .map(|(track, _)| track)
                        .collect();
                }
            };
            if in_grid_area {
                if columns_collapse {
                    uncollapsed_tracks.clone_from(&tracks);
                }
                shown_only(&mut tracks);
                if columns_collapse {
                    set_columns = set_columns
                        .into_iter()
                        .zip(collapsed_cols)
                        .filter(|(_, collapsed)| !**collapsed)
                        .map(|(set, _)| set)
                        .collect();
                }
            }
            let spacing_total = border_spacing.1 * (tracks.len() + 1) as f32;
            // The room the rows were given has the spacing of every visible
            // row taken out of it; the columns stack along that height with
            // spacing of their own, so all of it comes back.
            let floor = min_target
                .map_or(0.0, |room| room + spacing.height)
                .max(caption_inline_minimum - padding_border_size.height);
            let natural = tracks.iter().sum::<f32>() + spacing_total;
            let requested = inline_target.map_or(natural, |room| room + spacing.height);
            let capped = max_h_outer.map_or(requested, |maximum| {
                requested.min((maximum - padding_border_size.height).max(0.0))
            });
            let target = capped.max(floor);
            if target < natural {
                let mut minimum =
                    vertical_columns::minimum_tracks(doc, &grid, rows, border_spacing.1);
                if in_grid_area {
                    shown_only(&mut minimum);
                }
                vertical_columns::fit(&mut tracks, &minimum, (target - spacing_total).max(0.0));
            } else if target > natural {
                // The extra goes to the columns whose height nothing sets,
                // and to all of them only when every one is set (Chromium).
                let free: Vec<usize> = (0..tracks.len())
                    .filter(|&column| !set_columns.get(column).copied().unwrap_or(false))
                    .collect();
                if free.is_empty() {
                    grow_tracks(&mut tracks, target - natural);
                } else {
                    let mut grown: Vec<f32> = free.iter().map(|&column| tracks[column]).collect();
                    grow_tracks(&mut grown, target - natural);
                    for (&column, height) in free.iter().zip(grown) {
                        tracks[column] = height;
                    }
                }
            }
            if !in_grid_area {
                if columns_collapse {
                    uncollapsed_tracks.clone_from(&tracks);
                }
                shown_only(&mut tracks);
            }
            tracks
        } else {
            Vec::new()
        };
        // The rows were measured with the cells at their max-content inline
        // size, which leaves the content of each on as few lines as it can
        // take. Once the columns settle how much inline room each cell has,
        // its content wraps to that and the row takes the block extent it
        // ends up with (CSS Tables 3, "Row layout": the cells are laid out at
        // the used widths of their columns before the rows are sized).
        if vertical_writing {
            // A collapsed column keeps its part in sizing the rows, so its
            // cells wrap to the height it had before it collapsed.
            let all_tracks: Vec<f32> = if columns_collapse {
                let mut shown = vertical_tracks.iter();
                collapsed_cols
                    .iter()
                    .zip(&uncollapsed_tracks)
                    .map(|(&collapsed, &uncollapsed)| {
                        if collapsed {
                            uncollapsed
                        } else {
                            shown.next().copied().unwrap_or(uncollapsed)
                        }
                    })
                    .collect()
            } else {
                vertical_tracks.clone()
            };
            let column_count = all_tracks.len();
            let column_space = table_column_available_space(&pass.inputs, distrib_insets.width);
            let cell_widths: Vec<f32> = grid
                .cells
                .iter()
                .map(|cell| {
                    let start = usize::from(cell.col_start).min(column_count);
                    let end = start
                        .saturating_add(usize::from(cell.col_span))
                        .min(column_count);
                    if !table_writing_mode(doc, cell.node_id).is_vertical() {
                        // A horizontal cell's width is its inline size,
                        // which its columns' height leaves as it was, within
                        // the cell's intrinsic width limits.
                        let width = vertical_columns::horizontal_width(doc, cell.node_id);
                        let min_content = measure_cell_inline(
                            doc,
                            cell.node_id,
                            AvailableSpace::MIN_CONTENT,
                            SizingMode::InherentSize,
                        );
                        return constrain_cell_intrinsic_widths(
                            doc,
                            cell.node_id,
                            doc.nodes[cell.node_id].content_limits(),
                            min_content,
                            width,
                            &pass.inputs,
                            column_space,
                        )
                        .1;
                    }
                    let height = spanned_size(&all_tracks[start..end], border_spacing.1);
                    vertical_columns::width_at_height(doc, cell.node_id, height)
                })
                .collect();
            let floors = stated_row_widths(doc, &grid);
            let wrapped = vertical_row_widths(&grid, &cell_widths, border_spacing.0, &floors);
            if wrapped != vertical_natural_rows {
                let (rows, width) = vertical_width(wrapped);
                vertical_row_layout = Some(rows);
                final_width = width;
            }
        }
        // The spacing before the first column and after the last stays when
        // every column collapses.
        let vertical_gaps = if columns_collapse && vertical_tracks.is_empty() {
            2
        } else {
            vertical_tracks.len() + 1
        };
        let vertical_content_height =
            vertical_tracks.iter().sum::<f32>() + border_spacing.1 * vertical_gaps as f32;
        // A flex column retains the main size it assigns, but a row flex or
        // grid item gives up the collapsed rows' share of its cross size.
        let collapse_shrinks_table = collapsed_rows_share
            && target_room.is_some()
            && (owns_height || (!parent_is_flex_or_grid && assigned_grid_height.is_none()));
        let final_size = Size {
            width: final_width,
            height: if vertical_writing {
                vertical_content_height.max(caption_inline_minimum - padding_border_size.height)
                    + padding_border_size.height
            } else if collapse_shrinks_table {
                // The collapsed rows take their share with them; the maximum
                // still caps the rows that remain, without reapplying a minimum.
                clamp_min_max(
                    content_height + padding_border_size.height,
                    None,
                    max_h_outer,
                )
            } else if let Some(assigned) = assigned_grid_height {
                // The assigned height is outer already, and the table still
                // holds its rows (as with an authored height below).
                clamp_min_max(
                    f32_max_compat(assigned, content_height + padding_border_size.height),
                    min_h_outer,
                    max_h_outer,
                )
            } else {
                effective_known
                    .height
                    .map(|h| {
                        // Taffy reports authored definite table heights in the
                        // outer box-sizing domain, and so does a flex column
                        // for the main size it gives a table whose
                        // `flex-basis` is definite, as long as it has not
                        // grown or shrunk it: the height of the grid box
                        // alone, with the captions around it. (Once it is
                        // flexed the height is the wrapper's, which the
                        // assigned height above takes care of.) Other auto
                        // tables retain the legacy known-height normalization
                        // used by fragmentation.
                        // CSS 2.2 §17.5.3: a specified height is a minimum; the
                        // table still holds its rows and the spacing.
                        let outer_height = if specified_height.is_some() || parent_sizes_grid_alone
                        {
                            f32_max_compat(h, content_height + padding_border_size.height)
                        } else {
                            (h - padding_border_size.height).max(0.0) // cov:ignore: exercised by ignored exact table-fragmentation WPT.
                        };
                        clamp_min_max(outer_height, min_h_outer, max_h_outer)
                    })
                    .unwrap_or_else(|| {
                        clamp_min_max(
                            content_height + padding_border_size.height,
                            min_h_outer,
                            max_h_outer,
                        )
                    })
            },
        };

        let captions = if vertical_writing {
            layout_table_captions(doc, table_idx, final_size.width, Some(final_size.height))
        } else {
            std::mem::take(&mut early_captions)
        };
        let (wrapper_size, grid_origin) =
            position_table_captions(doc, table_idx, final_size, &captions, inputs.run_mode);
        let mut caption_candidates = captions.into_candidates(doc);
        oof_candidates.append(&mut caption_candidates);
        if inputs.run_mode == RunMode::ComputeSize {
            return Ok(LayoutOutput::from_outer_size(wrapper_size));
        }

        // Position cells: origin includes padding + collapsed outer border.
        let x_origin = pad.left
            + collapsed.outer_left
            // The rows of a vertical table run along the physical width,
            // so its collapsed columns leave this spacing alone.
            + if shown_columns == 0 && !fixed_columns_collapse && !vertical_writing {
                0.0
            } else {
                border_spacing.0
            }
            + grid_origin.x;
        let y_origin = pad.top + collapsed.outer_top + border_spacing.1 + grid_origin.y;
        // A separated gap is a negative overlap between adjoining tracks.
        // The gap after a column sits before the next column that shows, and
        // none sits before the first one.
        let mut seen_shown = false;
        let col_gaps: Vec<f32> = (0..collapsed_cols.len())
            .map(|column| {
                seen_shown |= !collapsed_cols[column];
                let next_shown = collapsed_cols.get(column + 1).is_some_and(|next| !next);
                if seen_shown && next_shown {
                    border_spacing.0
                } else {
                    0.0
                }
            })
            .collect();
        let col_steps = if collapse {
            collapsed.col_overlaps.clone()
        } else {
            col_gaps
                .iter()
                .take(usize::from(grid.n_cols).saturating_sub(1))
                .map(|gap| -*gap)
                .collect()
        };
        let row_steps = if collapse {
            collapsed.row_overlaps.clone()
        } else {
            row_gaps.iter().map(|gap| -*gap).collect()
        };
        let col_origins = track_origins(&column_widths, &col_steps, x_origin);
        let row_origins = track_origins(&row_heights, &row_steps, y_origin);
        let reverse_rows = matches!(
            table_writing_mode(doc, table_idx),
            WritingMode::VerticalRl | WritingMode::SidewaysRl
        );
        let vertical_row_origins = vertical_row_layout.as_ref().map(|rows| {
            rows.origins(
                x_origin,
                reverse_rows,
                (final_size.width - padding_border_size.width - border_spacing.0 * 2.0).max(0.0),
            )
        });
        let visible_rows = vertical_row_layout
            .as_ref()
            .map(|rows| rows.visible(collapsed_rows));
        let cell_candidates = place_cells(
            doc,
            &mut grid,
            CellPlacementTracks {
                column_widths: &column_widths,
                column_gaps: &col_gaps,
                collapsed_columns: collapsed_cols,
                row_heights: &row_heights,
                row_gaps: &row_gaps,
                collapsed_rows,
                column_origins: &col_origins,
                row_origins: &row_origins,
                row_spacing: border_spacing.1,
                mirrored_columns: (!vertical_writing && columns_backwards)
                    // The last origin is the far edge of the last column.
                    .then(|| (col_origins[0], col_origins[col_origins.len() - 1])),
                vertical_writing,
                vertical_rows: visible_rows,
                height_is_definite: vertical_writing || specified_height.is_some(),
                stretch_height_is_resolved: stretch_room.is_some(),
            },
            &mut oof_candidates,
        )?; // cov:ignore: failure is defensive; resolve_row_heights already validated these ranges and track_origins supplies every column origin.
        // The row the table starts with carries its baseline, collapsed or not:
        // Chromium reads it before it removes the collapsed rows, where CSS
        // Tables 3 §3.10.2 only says "first row". The cells that start in it,
        // align by a baseline and have something in flow to take one from
        // (a line, or a box with height of its own) supply it, the greatest
        // offset winning. With none, it is the lowest content edge among the
        // cells, measured as the row stretched them and capped at the first
        // row's height even when a cell spans later rows. A collapsed first
        // row has no extent, so the fallback edge is the row's top.
        let first_row_cells = || grid.cells.iter().filter(|cell| cell.row == 0);
        let first_row_baseline = first_row_cells()
            .filter(|cell| {
                cell.baseline_from_flow && cell_contributes_horizontal_baseline(doc, cell.node_id)
            })
            .map(|cell| cell.baseline)
            .reduce(f32::max)
            .unwrap_or_else(|| {
                first_row_cells()
                    .map(|cell| {
                        let content_edge = doc.nodes[cell.node_id].layout.size.height
                            - cell_block_end_edges(doc, cell);
                        content_edge.min(row_heights.first().copied().unwrap_or(0.0))
                    })
                    .fold(0.0, f32::max)
            });
        // A table without rows has no first baseline (CSS Tables 3 §3.10.2).
        doc.nodes[table_idx].table_first_baseline =
            (!collapsed_rows.is_empty()).then(|| row_origins[0] + first_row_baseline);
        if vertical_writing {
            let mut final_candidates = reposition_cells_for_vertical_writing(
                doc,
                &mut grid,
                VerticalPlacement {
                    inline_tracks: &vertical_tracks,
                    collapsed_columns: collapsed_cols,
                    rows: visible_rows.expect("vertical rows are measured"),
                    row_origins: vertical_row_origins
                        .as_deref()
                        .expect("vertical rows have origins"),
                    origin: Point {
                        x: x_origin,
                        y: y_origin,
                    },
                    spacing: border_spacing.1,
                    reverse: reverse_rows,
                    columns_backwards,
                },
                cell_candidates,
            );
            oof_candidates.append(&mut final_candidates);
        }
        let projected = projects_source_parts(doc, table_idx, &grid);
        let part_claimants = table_part_claimants(doc, table_idx, &oof_candidates);
        let parts = (projected || !part_claimants.is_empty()).then(|| {
            source_part_boxes(
                doc,
                table_idx,
                &grid,
                &column_widths,
                &row_heights,
                (&col_origins, &row_origins),
                visible_rows.map(|rows| VerticalPartRows {
                    rows,
                    origins: vertical_row_origins
                        .as_deref()
                        .expect("vertical rows have origins"),
                    inline_origin: y_origin,
                    inline_extent: spanned_size(&vertical_tracks, border_spacing.1),
                }),
            )
        });
        if let Some(parts) = &parts {
            dispatch_table_part_oof(doc, &part_claimants, parts, projected, &mut oof_candidates);
        }
        position_source_table_parts(doc, table_idx, &grid, parts.filter(|_| projected));
        Ok(table_layout_output(
            doc,
            table_idx,
            wrapper_size,
            oof_candidates,
            inputs.run_mode,
        ))
    };
    if let Some(borders) = &prepared.borders {
        border_scopes::with_table_borders(doc, borders, layout)
    } else {
        layout(doc)
    }
}

/// Whether `table`, a horizontal item of a grid or of a flex row, lays out
/// the height its parent sizes it by rather than letting the layout library
/// take that height from its style: the library measures the table instead.
/// The height its collapsed rows leave is the table's to measure, and so is
/// the height of a table with a caption in flow, whose `height` and limits are
/// those of its grid box with the caption on top of it (CSS Tables 3 section
/// 3): the row or track is as tall as the whole wrapper box, as in Chromium.
pub(super) fn item_owns_height(doc: &LayoutSession<'_>, table: usize) -> bool {
    item_height_owner(doc, table).is_some()
}

/// Why a horizontal table item of a grid or of a flex row owns its height
/// (see [`item_owns_height`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum HeightOwner {
    /// Its collapsed rows leave a height the library cannot tell.
    CollapsedRows,
    /// A caption in flow comes on top of the height it states.
    Caption,
}

/// Why `table` owns its height, or `None` where the layout library takes it
/// from the style of the table.
fn item_height_owner(doc: &LayoutSession<'_>, table: usize) -> Option<HeightOwner> {
    if doc.nodes[table].formatting_context != FormattingContext::Table
        || doc.nodes[table].layout_position() == Position::Absolute
        || table_writing_mode(doc, table).is_vertical()
    {
        return None;
    }
    let parent = doc.taffy_parent_of(table)?;
    match doc.nodes[parent].formatting_context {
        FormattingContext::Grid => {}
        FormattingContext::Flex
            if doc.physical_style(parent).flex_direction_is_row()
                != super::dispatch::used_writing_mode(doc, parent).is_vertical() => {}
        _ => return None,
    }
    if table_has_collapsed_rows(doc, table) {
        return Some(HeightOwner::CollapsedRows);
    }
    // A table with a ratio is left to the layout library where Chromium
    // matches what the library does with it: in a flex row when the table
    // states no size, the ratio gives the width from the height of the whole
    // wrapper box. The table applies the ratio itself only along the physical
    // axes of a horizontal parent.
    let style = doc.table_style(table);
    if style.aspect_ratio().is_some()
        && (super::dispatch::used_writing_mode(doc, parent).is_vertical()
            || doc.nodes[parent].formatting_context == FormattingContext::Flex
                && style.size().width.is_auto()
                && style.size().height.is_auto())
    {
        return None;
    }
    caption_in_flow(doc, table).then_some(HeightOwner::Caption)
}

pub(super) fn item_owns_width(doc: &LayoutSession<'_>, table: usize) -> bool {
    if doc.nodes[table].formatting_context != FormattingContext::Table
        || doc.nodes[table].layout_position() == Position::Absolute
        || !table_writing_mode(doc, table).is_vertical()
    {
        return false;
    }
    let Some(parent) = doc.taffy_parent_of(table) else {
        return false;
    };
    match doc.nodes[parent].formatting_context {
        FormattingContext::Grid => {}
        FormattingContext::Flex
            if doc.physical_style(parent).flex_direction_is_row()
                == super::dispatch::used_writing_mode(doc, parent).is_vertical() => {}
        _ => return false,
    }
    table_has_collapsed_rows(doc, table)
}

/// Whether the width of `table`, an item of a grid, is the one the table
/// lays itself out at rather than the one the grid assigns: a table in a
/// horizontal writing mode keeps the width its columns and its `width`,
/// `min-width` and `max-width` give it (CSS 2.1 section 17.5.2), whichever
/// size the grid stretched it to or clamped it by.
pub(super) fn item_sized_by_columns(doc: &LayoutSession<'_>, table: usize) -> bool {
    doc.nodes[table].formatting_context == FormattingContext::Table
        && doc.nodes[table].layout_position() != Position::Absolute
        && !table_writing_mode(doc, table).is_vertical()
        && doc
            .taffy_parent_of(table)
            .is_some_and(|parent| doc.nodes[parent].formatting_context == FormattingContext::Grid)
}

fn table_has_collapsed_rows(doc: &LayoutSession<'_>, table: usize) -> bool {
    let mut pending = doc.nodes[table].children.clone();
    while let Some(child) = pending.pop() {
        let node = &doc.nodes[child];
        if node.is_display_none() {
            continue;
        }
        if node.collapses_table_rows {
            return true;
        }
        // Cells and captions cannot contribute rows to this table's grid.
        if !matches!(
            node.display(),
            DisplayValue::TableCell | DisplayValue::TableCaption
        ) && node.formatting_context != FormattingContext::Table
        {
            pending.extend(node.children.iter().copied());
        }
    }
    false
}

pub(super) fn item_style<'a>(
    doc: &'a LayoutSession<'_>,
    table: usize,
    role: crate::layout::style_views::ReadRole,
) -> LayoutStyleView<'a> {
    let view = doc.query_style(table, role);
    let owns_width = item_owns_width(doc, table);
    let height_owner = if owns_width {
        None
    } else {
        item_height_owner(doc, table)
    };
    if !owns_width && height_owner.is_none() {
        return view;
    }
    let parent = doc.taffy_parent_of(table).expect("table item has a parent");
    let flex = doc.nodes[parent].formatting_context == FormattingContext::Flex;
    let parent_role = if flex {
        crate::layout::style_views::ReadRole::FlexContainer
    } else {
        crate::layout::style_views::ReadRole::GridContainer
    };
    let parent = doc.query_style(parent, parent_role);
    if owns_width {
        return view.with_collapsing_table_width(
            parent.align_items(),
            parent.justify_items(),
            flex,
        );
    }
    let view =
        view.with_collapsing_table_height(parent.align_items(), parent.justify_items(), flex);
    if height_owner == Some(HeightOwner::Caption) {
        view.with_visible_table_min_height()
    } else {
        view
    }
}

fn table_layout_output(
    doc: &LayoutSession<'_>,
    table: usize,
    size: Size<f32>,
    mut candidates: OofCandidates,
    run_mode: RunMode,
) -> LayoutOutput {
    let mut output = LayoutOutput::from_outer_size(size);
    if run_mode != RunMode::PerformLayout {
        return output;
    }
    // An inline-level table sits on the baseline of its first row (CSS 2.1
    // §10.8.1), and a flex or grid container aligns it by that baseline too.
    // The rows of a vertical table run across the line, so it has none.
    if !table_writing_mode(doc, table).is_vertical() {
        output.baselines.first = doc.nodes[table].table_first_baseline;
    }
    // A table has no last baseline: the block container around it takes its
    // first row for a first baseline only, so an inline-block that holds
    // nothing else sits on its bottom margin edge, as in Chromium.
    output.baselines.no_last = true;
    append_direct_table_oof_candidates(doc, table, &mut candidates);
    if candidates.is_empty() {
        return output;
    }
    let style = doc.table_style(table);
    let border = style.border().resolve_or_zero(Some(size.width));
    output.oof_candidates = candidates;
    output.oof_positioning_area = Some(OofPositioningArea {
        size: Size {
            width: (size.width - border.left - border.right).max(0.0),
            height: (size.height - border.top - border.bottom).max(0.0),
        },
        offset: Point {
            x: border.left,
            y: border.top,
        },
    });
    output
}

fn append_direct_table_oof_candidates(
    doc: &Document,
    table: usize,
    candidates: &mut OofCandidates,
) {
    for (order, &child) in doc.nodes[table].children.iter().enumerate() {
        if !doc.nodes[child].is_in_document()
            || doc.nodes[child].layout_position() != Position::Absolute
            // The table layout has always placed absolute captions at its
            // local origin; preserve that legacy geometry while dispatching
            // fixed captions against the page area.
            || doc.nodes[child].display() == DisplayValue::TableCaption
                && doc.nodes[child].position() == &PositionValue::Absolute
            // A box among the children that an anonymous cell wraps was
            // placed by that cell, at its static position there.
            || candidates
                .iter()
                .any(|candidate| usize::from(candidate.node) == child)
        {
            continue;
        }
        let position = if doc.nodes[child].position() == &PositionValue::Fixed {
            OofPosition::Fixed
        } else {
            OofPosition::Absolute
        };
        candidates.push(OofCandidate {
            node: NodeId::from(child),
            order: order as u32,
            position,
            static_position: Point {
                x: AxisStaticPosition::from_edge(0.0, AxisStaticEdge::Start),
                y: AxisStaticPosition::from_edge(0.0, AxisStaticEdge::Start),
            },
        });
    }
}

/// Whether the source rows and groups of `table` get parent-relative boxes.
///
/// Pagination needs parent-relative source boxes even when all cells are
/// explicit. Single-page callers retain their table-coordinate grid. The
/// parts of an anonymous table are DOM children of its parent, which places
/// them through their own boxes.
fn projects_source_parts(doc: &LayoutSession<'_>, table: usize, grid: &TableGrid) -> bool {
    doc.table_objects.project_explicit_parts
        || doc.is_anonymous_table(table)
        || grid
            .cells
            .iter()
            .any(|cell| doc.is_anonymous_cell(cell.node_id))
}

/// The rows and row groups of `table` that are the containing block of an
/// out-of-flow box in `candidates`, innermost first.
///
/// Taffy lays a table's cells out itself, so a row or row group that is a
/// containing block through `position`, a transform or a filter never sees
/// the boxes whose containing block it is.
fn table_part_claimants(
    doc: &LayoutSession<'_>,
    table: usize,
    candidates: &OofCandidates,
) -> Vec<usize> {
    let boundary = doc.table_parts_boundary(table);
    let mut seen = std::collections::HashSet::new();
    let mut claimants: Vec<usize> = Vec::new();
    for candidate in candidates.iter() {
        for id in doc
            .ancestors(usize::from(candidate.node))
            .take_while(|&id| id != boundary)
        {
            if is_source_table_part(doc, id)
                && seen.insert(id)
                && doc
                    .query_style(id, ReadRole::CoreContainer)
                    .is_containing_block()
                    != ContainingBlockClaims::NONE
            {
                claimants.push(id);
            }
        }
    }
    claimants.sort_by_cached_key(|&id| std::cmp::Reverse(doc.ancestors(id).count()));
    claimants
}

/// Lay out the candidates whose containing block is one of `claimants`,
/// rows and row groups, against the padding box that part has in `parts`.
/// What a part does not claim stays in `candidates`.
///
/// The candidates and the boxes laid out are in table coordinates until the
/// parts are projected, and relative to the part after that.
fn dispatch_table_part_oof(
    doc: &mut LayoutSession<'_>,
    claimants: &[usize],
    parts: &std::collections::HashMap<usize, BoxLayout>,
    projected: bool,
    candidates: &mut OofCandidates,
) {
    if claimants.is_empty() {
        return;
    }
    let mut pending = candidates.take();
    for &part in claimants {
        // A row of a nested table is in the claimants of the outer table
        // when it does not claim a box that passes through it, and the outer
        // table has no box for it.
        let Some(rect) = parts.get(&part).copied() else {
            continue;
        };
        let mut inside = OofCandidates::new();
        let mut outside = OofCandidates::new();
        for candidate in pending.iter() {
            if doc.is_ancestor_or_self(part, usize::from(candidate.node)) {
                inside.push(candidate);
            } else {
                outside.push(candidate);
            }
        }
        pending = outside;
        // The location of the part's box in the frame its children are
        // placed relative to.
        let frame = if projected {
            rect.location
        } else {
            Point::ZERO
        };
        inside.translate(Point {
            x: -frame.x,
            y: -frame.y,
        });
        let area = OofPositioningArea {
            size: rect.size,
            offset: Point {
                x: rect.location.x - frame.x,
                y: rect.location.y - frame.y,
            },
        };
        let mut result = crate::layout::dispatch::layout_container_candidates(
            doc,
            NodeId::from(part),
            &inside,
            area,
        );
        result.unclaimed.translate(frame);
        pending.append(&mut result.unclaimed);
    }
    *candidates = pending;
}

/// A part of an anonymous table that this pass does not place, such as an empty
/// row group or a column, must not keep a box from an earlier pass as its
/// table-relative box. The cells in `grid_cells` and the captions were placed
/// by this pass, and keep their boxes.
fn clear_unplaced_anonymous_parts(
    doc: &mut LayoutSession<'_>,
    table: usize,
    grid_cells: impl Iterator<Item = usize>,
) {
    let parts = doc
        .anonymous_table_parts(table)
        .unwrap_or_default()
        .to_vec();
    if parts.is_empty() {
        return;
    }
    let placed: rustc_hash::FxHashSet<usize> =
        grid_cells.chain(table_captions(doc, table)).collect();
    for part in parts {
        if !placed.contains(&part) {
            doc.nodes[part].layout = BoxLayout::new();
        }
    }
}

/// Give source rows and groups used boxes, while cell placement remains
/// measured in table coordinates until the final parent-relative projection.
/// `parts` are the boxes of the rows and row groups in table coordinates, or
/// `None` where the table keeps them unprojected.
fn position_source_table_parts(
    doc: &mut LayoutSession<'_>,
    table: usize,
    grid: &TableGrid,
    parts: Option<std::collections::HashMap<usize, BoxLayout>>,
) {
    let Some(parts) = parts else {
        return;
    };
    let boundary = doc.table_parts_boundary(table);
    clear_unplaced_anonymous_parts(doc, table, grid.cells.iter().map(|cell| cell.node_id));
    if doc.nodes[table].border_collapse != BorderCollapseValue::Collapse {
        // Only a part with some area can overlap a cell, so only those get a
        // slot; the others keep the empty list they start with.
        let mut slot_of: rustc_hash::FxHashMap<usize, usize> = Default::default();
        let mut slot_parts: Vec<(usize, BoxLayout)> = Vec::new();
        for (&id, &part) in &parts {
            doc.table_objects
                .part_background_cells
                .insert(id, Vec::new());
            if part.size.width > 0.0 && part.size.height > 0.0 {
                slot_of.insert(id, slot_parts.len());
                slot_parts.push((id, part));
            }
        }
        // The slots of the parts each row belongs to, from the row outward,
        // found once per row rather than once for every cell that spans it.
        let mut row_slots: Vec<Vec<usize>> = Vec::with_capacity(grid.rows.len());
        for &marker in &grid.rows {
            let mut slots = Vec::new();
            let mut source =
                AncestorCursor::new(Some(doc.ifc_source_owner(marker)), ParentRelation::Source);
            while let Some(id) = source.current() {
                if id == boundary {
                    break;
                }
                if let Some(&slot) = slot_of.get(&id) {
                    slots.push(slot);
                }
                source.advance(doc);
            }
            row_slots.push(slots);
        }
        // Rows one after the other that belong to the same parts add nothing
        // the first of them did not, for any cell: `next_run[row]` is the first
        // row after `row` that belongs to other parts. Rows too short for a
        // part of their own, empty rows of one group, make a run.
        let mut next_run = vec![0usize; row_slots.len()];
        for row in (0..row_slots.len()).rev() {
            next_run[row] = if row_slots.get(row + 1) == Some(&row_slots[row]) {
                next_run[row + 1]
            } else {
                row + 1
            };
        }
        // Visit only the rows occupied by each cell. Scanning the whole cell
        // grid for every row would be quadratic. A part reached through
        // several rows of one cell, a row group say, takes the cell once: the
        // number of the cell marks the slot.
        let mut backgrounds: Vec<Vec<raikiri_traits::PaintRect>> =
            vec![Vec::new(); slot_parts.len()];
        let mut listed_for = vec![0usize; slot_parts.len()];
        let mut shown_cells = 0usize;
        for cell in &grid.cells {
            if doc
                .ifc_layout_node(cell.node_id)
                .expect("table box layout view")
                .hides_empty_table_cell
            {
                continue;
            }
            let layout = cell
                .resolved
                .expect("cells were positioned before source parts");
            shown_cells += 1;
            let end_row = (usize::from(cell.row) + usize::from(cell.row_span)).min(grid.rows.len());
            let mut row = usize::from(cell.row);
            while row < end_row {
                #[cfg(test)]
                PART_ROW_VISITS.with(|count| count.set(count.get() + 1));
                for &slot in &row_slots[row] {
                    if listed_for[slot] == shown_cells {
                        continue;
                    }
                    listed_for[slot] = shown_cells;
                    let part = &slot_parts[slot].1;
                    let left = part.location.x.max(layout.location.x);
                    let top = part.location.y.max(layout.location.y);
                    let right = (part.location.x + part.size.width)
                        .min(layout.location.x + layout.size.width);
                    let bottom = (part.location.y + part.size.height)
                        .min(layout.location.y + layout.size.height);
                    if right > left && bottom > top {
                        backgrounds[slot].push(raikiri_traits::PaintRect::new(
                            left - part.location.x,
                            top - part.location.y,
                            right - left,
                            bottom - top,
                        ));
                    }
                }
                row = next_run[row];
            }
        }
        for ((id, _), rects) in slot_parts.iter().zip(backgrounds) {
            doc.table_objects.part_background_cells.insert(*id, rects);
        }
    }
    let origin_of = |owner: usize| {
        doc.inclusive_ancestors(owner)
            .take_while(|&id| id != boundary)
            .find_map(|id| parts.get(&id))
            .map_or(Point::ZERO, |part| part.location)
    };
    let mut projected = Vec::new();
    for (&id, &part) in &parts {
        let parent = doc.parent_of(id).map_or(Point::ZERO, origin_of);
        let mut layout = part;
        layout.location.x -= parent.x;
        layout.location.y -= parent.y;
        projected.push((id, layout));
    }
    let mut offsets = Vec::new();
    for cell in &grid.cells {
        let owner = doc.ifc_source_owner(cell.node_id);
        let parent = if doc.is_anonymous_cell(cell.node_id) {
            Some(owner)
        } else {
            doc.parent_of(owner)
        };
        offsets.push((cell.node_id, parent.map_or(Point::ZERO, origin_of)));
    }
    for (id, layout) in projected {
        doc.table_objects.materialized_parts.insert(id);
        doc.store_layout(id, &layout);
    }
    for (key, offset) in offsets {
        let node = doc.table_layout_node_mut(key);
        node.layout.location.x -= offset.x;
        node.layout.location.y -= offset.y;
        if doc.is_anonymous_cell(key) {
            let root = doc
                .ifc_layout_node(key)
                .expect("anonymous cell layout view");
            let children = if root.is_ifc_root() {
                root.ifc_boxes()
            } else {
                root.children.clone()
            };
            for child in children {
                doc.nodes[child].layout.location.x -= offset.x;
                doc.nodes[child].layout.location.y -= offset.y;
            }
        }
    }
    doc.place_anonymous_table_parts(table);
}

struct VerticalPartRows<'a> {
    rows: RowTrackView<'a>,
    origins: &'a [f32],
    inline_origin: f32,
    inline_extent: f32,
}

/// The boxes of the rows and row groups of `table` in table coordinates:
/// each part spans the rows of the cells it holds.
fn source_part_boxes(
    doc: &Document,
    table: usize,
    grid: &TableGrid,
    columns: &[f32],
    rows: &[f32],
    origins: (&[f32], &[f32]),
    vertical: Option<VerticalPartRows<'_>>,
) -> std::collections::HashMap<usize, BoxLayout> {
    let boundary = doc.table_parts_boundary(table);
    let mut parts: std::collections::HashMap<usize, BoxLayout> = Default::default();
    let (col_x, row_y) = origins;
    let width = col_x
        .get(columns.len().saturating_sub(1))
        .zip(columns.last())
        .map_or(0.0, |(x, width)| {
            x + width - col_x.first().copied().unwrap_or(0.0)
        });
    for (index, &marker) in grid.rows.iter().enumerate() {
        let mut rect = BoxLayout::new();
        rect.location = Point {
            x: col_x.first().copied().unwrap_or(0.0),
            y: row_y[index],
        };
        rect.size = Size {
            width,
            height: rows[index],
        };
        if let Some(vertical) = &vertical {
            rect.location = Point {
                x: vertical.origins[index],
                y: vertical.inline_origin,
            };
            rect.size = Size {
                width: vertical.rows.widths[index],
                height: vertical.inline_extent,
            };
        }
        for id in doc
            .inclusive_ancestors(doc.ifc_source_owner(marker))
            .take_while(|&id| id != boundary)
        {
            if is_source_table_part(doc, id) {
                parts
                    .entry(id)
                    .and_modify(|part| extend_part_bounds(part, &rect))
                    .or_insert(rect);
            }
        }
    }
    parts
}

fn is_source_table_part(doc: &Document, id: usize) -> bool {
    matches!(
        doc.nodes[id].display(),
        DisplayValue::TableRow
            | DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup
    )
}

fn extend_part_bounds(part: &mut BoxLayout, other: &BoxLayout) {
    let right = (part.location.x + part.size.width).max(other.location.x + other.size.width);
    let bottom = (part.location.y + part.size.height).max(other.location.y + other.size.height);
    part.location.x = part.location.x.min(other.location.x);
    part.location.y = part.location.y.min(other.location.y);
    part.size = Size {
        width: right - part.location.x,
        height: bottom - part.location.y,
    };
}

#[inline(always)]
fn f32_max_compat(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

struct DepthGuard;
impl Drop for DepthGuard {
    fn drop(&mut self) {
        depth_exit();
    }
}

// ---------------------------------------------------------------------------
// Grid construction
// ---------------------------------------------------------------------------

fn table_column_error() -> raikiri_traits::LayoutError {
    raikiri_traits::LayoutError::Internal {
        message: "table column grid exceeds supported bounds".to_owned(),
    }
}

fn next_table_column(column: u16, span: u16) -> Result<u16, raikiri_traits::LayoutError> {
    column.checked_add(span).ok_or_else(table_column_error)
}

fn cell_column_range(
    cell: &CellPlacement,
    columns: usize,
) -> Result<std::ops::Range<usize>, raikiri_traits::LayoutError> {
    let start = usize::from(cell.col_start);
    let end = start + usize::from(cell.col_span);
    if start >= end || end > columns {
        return Err(table_column_error());
    }
    Ok(start..end)
}

#[cfg(test)]
fn build_table_grid(
    doc: &LayoutSession<'_>,
    table_idx: usize,
) -> Result<TableGrid, raikiri_traits::LayoutError> {
    Ok(finish_table_grid(
        doc,
        table_idx,
        build_table_placement(doc, table_idx)?,
    ))
}

/// The table's cells placed on its grid, with every column the rows, row
/// spans and `<col>` elements reach. The columns that the table then leaves
/// out depend on sizes that probes may override, so [`finish_table_grid`]
/// removes them on each use.
fn build_table_placement(
    doc: &LayoutSession<'_>,
    table_idx: usize,
) -> Result<TableGrid, raikiri_traits::LayoutError> {
    #[cfg(test)]
    GRID_BUILDS.with(|count| count.set(count.get() + 1));
    let mut rows: Vec<usize> = Vec::new();
    let mut cells: Vec<CellPlacement> = Vec::new();
    let mut n_cols: u16 = 0;
    if let Some(projected_rows) = doc.table_objects.rows.get(&table_idx) {
        for projected in projected_rows {
            rows.push(projected.marker);
            let row = u16::try_from(rows.len() - 1).map_err(|_| table_column_error())?;
            let mut col = 0;
            for &node_id in &projected.cells {
                let anonymous = doc.is_anonymous_cell(node_id);
                let col_span = if anonymous {
                    1
                } else {
                    get_colspan(doc, node_id)
                };
                let row_span = if anonymous {
                    1
                } else {
                    get_rowspan(doc, node_id)
                };
                let next_col = next_table_column(col, col_span)?;
                let (specified_width, specified_min_width) = cell_specified_widths(doc, node_id);
                cells.push(CellPlacement {
                    node_id,
                    row,
                    col_start: col,
                    col_span,
                    row_span,
                    specified_width,
                    percent_border_padding: 0.0,
                    specified_min_width,
                    resolved: None,
                    natural_height: 0.0,
                    measured_height: 0.0,
                    alignment: None,
                    baseline: 0.0,
                    baseline_from_flow: false,
                    row_pass: None,
                });
                col = next_col;
            }
            n_cols = n_cols.max(col);
        }
    } else {
        collect_rows(doc, table_idx, &mut rows, &mut cells, &mut n_cols)?;
    }
    n_cols = n_cols.max(rowspan::reserve_columns(doc, table_idx, &rows, &mut cells)?);
    let col_widths = collect_col_widths(doc, table_idx)?;
    n_cols = n_cols.max(col_widths.len() as u16);
    Ok(TableGrid {
        n_cols,
        rows,
        cells,
        col_widths,
        merged_columns: Vec::new(),
    })
}

/// `grid`, as [`build_table_placement`] built it, without the columns that
/// [`merged_columns`] leaves out, and with every column a streamed window
/// measured.
fn finish_table_grid(doc: &LayoutSession<'_>, table_idx: usize, grid: TableGrid) -> TableGrid {
    let merged = merged_columns(doc, table_idx, &grid);
    let mut grid = if merged.contains(&true) {
        TableGrid {
            merged_columns: merged.clone(),
            ..without_collapsed_columns(&grid, &merged, true)
        }
    } else {
        TableGrid {
            merged_columns: merged,
            ..grid
        }
    };
    if let Some(WindowColumns::Apply(measured)) = &doc.document.window_columns {
        // Each measurement vector was allocated from a u16 grid column count.
        grid.n_cols = grid
            .n_cols
            .max(u16::try_from(measured.len()).expect("table column count"));
    }
    grid
}

/// Authored sizing of one `<col>`: width + min/max-width (lengths only;
/// percentages and calc-with-percentage are indefinite at column-measure
/// time and handled by the caller).
#[derive(Debug, Clone, Copy)]
struct ColSizing {
    width: Dimension,
    min_width: Dimension,
    max_width: Dimension,
}

/// Authored `<col>` sizing in grid order, one entry per column.
///
/// The columns come from [`each_column_run`], so `span` (HTML §4.9.8, max
/// 1000) expands to that many entries and `display: contents` wrappers are
/// looked through.
fn collect_col_widths(
    doc: &LayoutSession<'_>,
    table_idx: usize,
) -> Result<Vec<ColSizing>, raikiri_traits::LayoutError> {
    let mut out = Vec::new();
    let mut too_many = false;
    each_column_run(doc, table_idx, |sizing_node, _, span| {
        let style = doc.table_style(sizing_node);
        let sizing = ColSizing {
            width: style.size().width,
            min_width: style.min_size().width.into(),
            max_width: style.max_size().width.into(),
        };
        if span > usize::from(u16::MAX) - out.len() {
            too_many = true;
        } else {
            out.extend(std::iter::repeat_n(sizing, span));
        }
    });
    if too_many {
        return Err(table_column_error());
    }
    Ok(out)
}

/// The columns of `grid` that the table leaves out before it sizes its
/// columns: those in which no cell starts and whose `<col>` or `<colgroup>`
/// states no width above zero, as a length or a percentage. Chromium merges
/// such a column away together with the spacing beside it, so a cell that
/// spans it, or a `<col>` with only `min-width` or `max-width`, adds no
/// width. A table with the fixed layout algorithm keeps all its columns,
/// and so does a vertical table, whose `<col>` elements size their columns
/// with `height`. A table streamed in row windows keeps them too, since each
/// window sees only some of the cells and all windows share one set of
/// column widths.
fn merged_columns(doc: &LayoutSession<'_>, table_idx: usize, grid: &TableGrid) -> Vec<bool> {
    let fixed = doc.nodes[table_idx].table_layout == TableLayoutValue::Fixed
        && !doc.table_style(table_idx).size().width.is_auto();
    if fixed
        || doc.document.window_columns.is_some()
        || table_writing_mode(doc, table_idx).is_vertical()
    {
        return Vec::new();
    }
    let mut merged = vec![true; usize::from(grid.n_cols)];
    for cell in &grid.cells {
        merged[usize::from(cell.col_start)] = false;
    }
    for (column, sizing) in merged.iter_mut().zip(&grid.col_widths) {
        let sized = match sizing.width.expand() {
            ExpandedDimension::Length(width) | ExpandedDimension::Percent(width) => width > 0.0,
            _ => false,
        };
        *column &= !sized;
    }
    merged
}

/// `per_column`, one entry for each column of the `<col>` and `<colgroup>`
/// elements, without the columns in `merged`.
fn without_merged<T>(per_column: Vec<T>, merged: &[bool]) -> Vec<T> {
    if !merged.contains(&true) {
        return per_column;
    }
    per_column
        .into_iter()
        .enumerate()
        .filter(|(column, _)| !merged.get(*column).copied().unwrap_or(false))
        .map(|(_, value)| value)
        .collect()
}

/// Whether `visibility: collapse` removes a column of the table `table_idx`.
pub(crate) fn has_collapsed_column(doc: &Document, table_idx: usize) -> bool {
    let mut collapsed = false;
    each_column_run(doc, table_idx, |_, run_collapsed, _| {
        collapsed |= run_collapsed
    });
    collapsed
}

/// Columns removed by `visibility: collapse` on the `<col>` or its
/// `<colgroup>` (CSS Tables 3, "Visibility-collapse rendering"), one entry
/// per grid column.
fn collapsed_columns(doc: &Document, table_idx: usize, grid: &TableGrid) -> Vec<bool> {
    let mut out = Vec::new();
    // `collect_col_widths` has already rejected a column count past `u16`.
    each_column_run(doc, table_idx, |_, collapsed, span| {
        out.extend(std::iter::repeat_n(collapsed, span));
    });
    let mut out = without_merged(out, &grid.merged_columns);
    out.resize(usize::from(grid.n_cols), false);
    out
}

/// Walks the table's `<col>` and `<colgroup>` children in grid order and
/// calls `each` with the node that sizes a run of columns, whether the run
/// is collapsed, and its length. `span` (HTML §4.9.8, max 1000) sets the
/// length; a `<colgroup>` without `<col>` children stands for its own `span`
/// columns and sizes them itself. Direct `<col>` children (anonymous
/// colgroup) are included in DOM order. A `display: contents` element makes
/// no box, so its children take its place, both under the table and under a
/// `<colgroup>`.
fn each_column_run(doc: &Document, table_idx: usize, mut each: impl FnMut(usize, bool, usize)) {
    fn col_span(doc: &Document, node_id: usize) -> usize {
        doc.ifc_layout_node(node_id)
            .expect("table box layout view")
            .attribute("span")
            .and_then(|value| value.parse::<usize>().ok())
            .map_or(1, |v| v.clamp(1, 1000))
    }
    // The children of `parent` that take part in the table, with each
    // `display: contents` child replaced by its own children. Hidden HTML
    // elements that stay unrendered (`script` without an author display,
    // `template`, ...) drop out together with their subtrees, as they do
    // from the table's row projection.
    // spec: https://www.w3.org/TR/css-display-3/#valdef-display-contents
    fn box_children(doc: &Document, parent: usize, out: &mut Vec<usize>) {
        // An explicit stack keeps deeply nested wrappers off the call stack.
        let mut pending: Vec<usize> = doc.nodes[parent].children.iter().rev().copied().collect();
        while let Some(child_id) = pending.pop() {
            if !doc.nodes[child_id].is_in_document()
                || doc.nodes[child_id].is_unrendered_html_element()
            {
                continue;
            }
            if doc.nodes[child_id].display() == DisplayValue::Contents {
                pending.extend(doc.nodes[child_id].children.iter().rev());
            } else {
                out.push(child_id);
            }
        }
    }
    let mut table_children = Vec::new();
    box_children(doc, table_idx, &mut table_children);
    let mut group_children = Vec::new();
    for child_id in table_children {
        match doc.nodes[child_id].display() {
            DisplayValue::TableColumnGroup => {
                let group_collapsed = doc.nodes[child_id].collapses_table_columns;
                let mut has_columns = false;
                group_children.clear();
                box_children(doc, child_id, &mut group_children);
                for &col_id in &group_children {
                    match doc.nodes[col_id].display() {
                        DisplayValue::TableColumn => {}
                        // A `<col>` that generates no box still ends the
                        // group's own `span`.
                        DisplayValue::None => {
                            has_columns = true;
                            continue;
                        }
                        _ => continue,
                    }
                    has_columns = true;
                    each(
                        col_id,
                        group_collapsed || doc.nodes[col_id].collapses_table_columns,
                        col_span(doc, col_id),
                    );
                }
                if !has_columns {
                    each(child_id, group_collapsed, col_span(doc, child_id));
                }
            }
            DisplayValue::TableColumn => {
                each(
                    child_id,
                    doc.nodes[child_id].collapses_table_columns,
                    col_span(doc, child_id),
                );
            }
            _ => {}
        }
    }
}

/// Visual section ordering for a table's direct children.
///
/// CSS 2.1 §17.5 orders the (single) thead before tbody rows and the
/// (single) tfoot after them. With repeated groups (author error, exercised
/// by WPT css/css-tables/row-group-order) engines keep DOM order except the
/// FIRST header group floats to the top and the FIRST footer group sinks to
/// the bottom — matching `HTMLTableElement.tHead`/`tFoot` (first match) and
/// reproducing row-group-order-ref exactly. Nested groups keep DOM order.
fn section_order(order: &mut [usize], displays: &[DisplayValue]) {
    let first_head = order
        .iter()
        .find(|&&i| displays[i] == DisplayValue::TableHeaderGroup)
        .copied();
    let first_foot = order
        .iter()
        .find(|&&i| displays[i] == DisplayValue::TableFooterGroup)
        .copied();
    order.sort_by_key(|&i| {
        if Some(i) == first_head {
            0u8
        } else if Some(i) == first_foot {
            2u8
        } else {
            1u8
        }
    });
}

fn collect_rows(
    doc: &LayoutSession<'_>,
    container_idx: usize,
    rows: &mut Vec<usize>,
    cells: &mut Vec<CellPlacement>,
    n_cols: &mut u16,
) -> Result<(), raikiri_traits::LayoutError> {
    collect_rows_inner(doc, container_idx, rows, cells, n_cols, true)
}

fn collect_rows_inner(
    doc: &LayoutSession<'_>,
    container_idx: usize,
    rows: &mut Vec<usize>,
    cells: &mut Vec<CellPlacement>,
    n_cols: &mut u16,
    reorder_sections: bool,
) -> Result<(), raikiri_traits::LayoutError> {
    let mut pending: Vec<usize> = Vec::new();

    let len = doc.nodes[container_idx].children.len();
    // At table level, float the first header group to the top and sink
    // the first footer group to the bottom (stable otherwise). Nested
    // groups keep DOM order.
    let order: Vec<usize> = if reorder_sections {
        let mut idxs: Vec<usize> = (0..len).collect();
        let displays: Vec<DisplayValue> = idxs
            .iter()
            .map(|&i| doc.nodes[doc.nodes[container_idx].children[i]].display())
            .collect();
        section_order(&mut idxs, &displays);
        idxs
    } else {
        (0..len).collect()
    };
    for i in order {
        let child_id = doc.nodes[container_idx].children[i];
        if !doc.nodes[child_id].is_in_document() {
            continue;
        }
        // Character data carries no grid structure: inter-cell whitespace
        // must not flush a pending anonymous row (each whitespace run would
        // otherwise split sibling cells into separate single-cell rows), and
        // text has no children to recurse into. Non-whitespace text directly
        // under table wrappers is dropped either way today (anonymous-cell
        // wrapping is out of scope), so skipping changes nothing for it.
        if !matches!(doc.nodes[child_id].data, crate::node::NodeData::Element(_)) {
            continue;
        }
        let disp = doc.nodes[child_id].display();
        let is_row = disp == DisplayValue::TableRow;
        let is_cell = disp == DisplayValue::TableCell;
        // Treat row-group / header / footer / contents as anonymous group
        let is_row_group = matches!(
            disp,
            DisplayValue::TableRowGroup
                | DisplayValue::TableHeaderGroup
                | DisplayValue::TableFooterGroup
                | DisplayValue::TableColumnGroup
                | DisplayValue::TableColumn
        );
        // `contents` acts as anonymous row-group per Blitz port, but for raikiri we treat similarly
        let is_contents = disp == DisplayValue::Contents;

        if is_row {
            flush_pending(doc, &mut pending, rows, cells, n_cols)?;
            collect_cells_in_row(doc, child_id, rows, cells, n_cols)?;
        } else if is_cell {
            pending.push(child_id);
        } else if is_row_group || is_contents {
            // Anonymous row-group: recurse. But flush pending first (cells cannot cross row-group boundary)
            flush_pending(doc, &mut pending, rows, cells, n_cols)?;
            collect_rows_inner(doc, child_id, rows, cells, n_cols, false)?;
        } else {
            // Non-table descendent (e.g., caption, div inside table). For initial implementation, skip but flush pending.
            flush_pending(doc, &mut pending, rows, cells, n_cols)?;
            // If this is a caption etc., ignore for grid. If it's inside table but not row/cell,
            // recursion not needed - those children are not part of table grid.
            // However if it's a plain div wrapping rows (anomalous), recurse to find rows inside.
            // Heuristic: recurse if it has children that could be rows/cells.
            if !doc.nodes[child_id].children.is_empty() {
                // Only recurse if container might hold rows; avoid diving into block content inside cells.
                // We treat any block container directly under table that contains row-like descendants as group.
                // Simple: recurse
                collect_rows_inner(doc, child_id, rows, cells, n_cols, false)?;
            }
        }
    }
    flush_pending(doc, &mut pending, rows, cells, n_cols)
}

fn flush_pending(
    doc: &LayoutSession<'_>,
    pending: &mut Vec<usize>,
    rows: &mut Vec<usize>,
    cells: &mut Vec<CellPlacement>,
    n_cols: &mut u16,
) -> Result<(), raikiri_traits::LayoutError> {
    if pending.is_empty() {
        return Ok(());
    }
    // Anonymous row: borrow first cell's id as row marker (not used for layout beyond count)
    push_row(doc, pending[0], pending.drain(..), rows, cells, n_cols)
}

fn collect_cells_in_row(
    doc: &LayoutSession<'_>,
    row_id: usize,
    rows: &mut Vec<usize>,
    cells: &mut Vec<CellPlacement>,
    n_cols: &mut u16,
) -> Result<(), raikiri_traits::LayoutError> {
    // Only collect cells; non-cell children are anonymous? Per spec, non-cell child of a row
    // is wrapped in anonymous cell — for initial implementation we skip non-cells inside row.
    let row_cells = doc.nodes[row_id]
        .children
        .iter()
        .copied()
        .filter(|&cell_id| {
            doc.nodes[cell_id].is_in_document()
                && doc.nodes[cell_id].display() == DisplayValue::TableCell
        });
    push_row(doc, row_id, row_cells, rows, cells, n_cols)
}

/// Append row `row_id` and place `row_cells` in it left to right, each
/// starting where the one before it ends.
/// Reject unrepresentable row indices before appending any cell placements.
fn push_row(
    doc: &LayoutSession<'_>,
    row_id: usize,
    row_cells: impl IntoIterator<Item = usize>,
    rows: &mut Vec<usize>,
    cells: &mut Vec<CellPlacement>,
    n_cols: &mut u16,
) -> Result<(), raikiri_traits::LayoutError> {
    rows.push(row_id);
    let row_ix = u16::try_from(rows.len() - 1).map_err(|_| table_column_error())?;
    let mut col: u16 = 0;
    for cell_id in row_cells {
        let col_span = get_colspan(doc, cell_id);
        let next_col = next_table_column(col, col_span)?;
        let row_span = get_rowspan(doc, cell_id);
        let (specified_width, specified_min_width) = cell_specified_widths(doc, cell_id);
        cells.push(CellPlacement {
            node_id: cell_id,
            row: row_ix,
            col_start: col,
            col_span,
            row_span,
            specified_width,
            percent_border_padding: 0.0,
            specified_min_width,
            resolved: None,
            natural_height: 0.0,
            measured_height: 0.0,
            alignment: None,
            baseline: 0.0,
            baseline_from_flow: false,
            row_pass: None,
        });
        col = next_col;
    }
    *n_cols = (*n_cols).max(col);
    Ok(())
}

/// Cell `colspan` per WHATWG HTML 4.9.12.1 ("Forming a table", "Cells" step):
/// a missing attribute, a parse failure, or a zero value defaults to 1,
/// and values greater than 1000 clamp to 1000 (mirroring the `colSpan`
/// IDL `ReflectRange=(1, 1000)`).
///
/// Note: the full "rules for parsing non-negative integers" tolerance
/// (surrounding whitespace, trailing junk) is intentionally not implemented;
/// the value must parse as a plain unsigned integer, anything else falls
/// back to 1.
fn get_colspan(doc: &Document, node_id: usize) -> u16 {
    // Parse wide (u32) so huge values (e.g. "100000", which overflows u16)
    // clamp to 1000 instead of failing to parse and falling back to 1.
    doc.ifc_layout_node(node_id)
        .expect("table box layout view")
        .attribute("colspan")
        .and_then(|value| value.parse::<u32>().ok())
        .map_or(1, |v| v.clamp(1, 1000) as u16)
}

pub(super) fn get_rowspan(doc: &Document, node_id: usize) -> u16 {
    doc.ifc_layout_node(node_id)
        .expect("table box layout view")
        .attribute("rowspan")
        .and_then(|value| {
            let digits = value.strip_prefix('+').unwrap_or(value);
            if digits.is_empty() {
                return None;
            }
            // Saturate any digit count, but still reject invalid suffixes.
            digits.bytes().try_fold(0_u16, |span, digit| {
                digit.is_ascii_digit().then(|| {
                    span.saturating_mul(10)
                        .saturating_add(u16::from(digit - b'0'))
                })
            })
        })
        .map_or(1, |v| {
            // HTML §4.9.9: rowspan=0 spans to the end of the table section.
            // The reservation pass clamps this sentinel to the source row
            // group before layout consumes the grid.
            if v == 0 { u16::MAX } else { v.min(65534) }
        })
}

// ---------------------------------------------------------------------------
// Measure cells
// ---------------------------------------------------------------------------

fn measure_cell_inline(
    doc: &mut LayoutSession<'_>,
    cell_id: usize,
    axis: AvailableSpace,
    sizing_mode: SizingMode,
) -> f32 {
    layout_phase!(cell_widths);
    // Only the width is read. A cell whose content is one horizontal
    // paragraph without boxes of its own gets it from the paragraph's
    // intrinsic widths, without breaking it into lines; the size cached for
    // that probe would carry no height, so the cell's cache is restored.
    let width_only = is_plain_paragraph_cell(doc, cell_id);
    let max_content = axis == AvailableSpace::MAX_CONTENT;
    let content_size = sizing_mode == SizingMode::ContentSize;
    let key = (cell_id, max_content, content_size);
    if width_only && let Some(width) = doc.cell_paragraph_width(key) {
        layout_phase!(cell_width_checks);
        debug_assert!(
            (probe_cell_inline(doc, cell_id, axis, sizing_mode, true).0 - width).abs() < 0.01,
            "the width kept for cell {cell_id} is not the one a probe measures"
        );
        return width;
    }
    #[cfg(test)]
    tests::CELL_WIDTH_MEASURES.with(|count| count.set(count.get() + 1));
    let (width, paragraph) = probe_cell_inline(doc, cell_id, axis, sizing_mode, width_only);
    if width_only {
        doc.keep_cell_paragraph_width(key, width);
    }
    // The cell adds its padding and border to the paragraph's width, the same
    // under either constraint unless a size of its own bounds the sum. The
    // other width is then the paragraph's other width and the same edges.
    if let Some(paragraph) = paragraph
        && cell_adds_only_its_edges(doc, cell_id)
    {
        let (asked, other) = if max_content {
            (paragraph.max_content, paragraph.min_content)
        } else {
            (paragraph.min_content, paragraph.max_content)
        };
        if paragraph.answered == asked {
            doc.keep_cell_paragraph_width(
                (cell_id, !max_content, content_size),
                width - asked + other,
            );
        }
    }
    width
}

/// Whether the width of `cell` is its content's and its own padding and
/// border, with no `width`, `min-width` or `max-width` of its own to bound it.
fn cell_adds_only_its_edges(doc: &LayoutSession<'_>, cell: usize) -> bool {
    let style = doc.table_style(cell);
    style.size().width.is_auto()
        && Dimension::from(style.min_size().width).is_auto()
        && Dimension::from(style.max_size().width).is_auto()
}

/// One layout of `cell_id` for its width under `axis`, and for a width-only
/// probe what the paragraph inside has to say about both intrinsic widths.
fn probe_cell_inline(
    doc: &mut LayoutSession<'_>,
    cell_id: usize,
    axis: AvailableSpace,
    sizing_mode: SizingMode,
    width_only: bool,
) -> (f32, Option<crate::layout::context::IfcProbeWidths>) {
    let saved_cache = width_only.then(|| doc.clone_layout_cache(cell_id));
    doc.context.ifc_width_probe = width_only;
    doc.context.ifc_probe_widths = None;
    // Use a fresh measure: indefinite parent size so that % widths resolve to auto (spec §2.3).
    // Height available is MAX_CONTENT (intrinsic).
    let output = doc.compute_child_layout(
        NodeId::from(cell_id),
        LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode,
            axis: RequestedAxis::Horizontal,
            known_dimensions: Size::NONE,
            parent_size: Size::NONE,
            available_space: Size {
                width: axis,
                height: AvailableSpace::MAX_CONTENT,
            },
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        },
    );
    doc.context.ifc_width_probe = false;
    let paragraph = doc.context.ifc_probe_widths.take().filter(|_| width_only);
    if let Some(cache) = saved_cache {
        doc.restore_layout_cache(cell_id, cache);
    }
    (output.size.width, paragraph)
}

/// What a kept width was measured for: the cell, whether under max-content
/// (else min-content), and whether as the content's own size.
type CellParagraphKey = (usize, bool, bool);

/// See [`LayoutContext::cell_paragraph_widths`](crate::layout::context::LayoutContext).
#[derive(Debug, Default)]
pub(in crate::layout) struct CellParagraphWidths {
    generation: Option<crate::layout::cache_context::CacheEpoch>,
    widths: rustc_hash::FxHashMap<CellParagraphKey, f32>,
}

impl LayoutSession<'_> {
    /// The generation the layout caches are valid in now. A style override or
    /// a box entered in another view moves it, and every cached result of an
    /// earlier generation stops being read; the kept widths follow the same
    /// rule.
    fn cell_paragraph_generation(&mut self) -> crate::layout::cache_context::CacheEpoch {
        self.sync_layout_cache_mutations();
        self.document.layout_cache_context.epoch()
    }

    fn cell_paragraph_width(&mut self, key: CellParagraphKey) -> Option<f32> {
        let generation = self.cell_paragraph_generation();
        let kept = &self.context.cell_paragraph_widths;
        (kept.generation == Some(generation))
            .then(|| kept.widths.get(&key).copied())
            .flatten()
    }

    fn keep_cell_paragraph_width(&mut self, key: CellParagraphKey, width: f32) {
        let generation = self.cell_paragraph_generation();
        let kept = &mut self.context.cell_paragraph_widths;
        if kept.generation != Some(generation) {
            kept.widths.clear();
            kept.generation = Some(generation);
        }
        kept.widths.insert(key, width);
    }
}

#[derive(Clone, Copy)]
struct IntrinsicSizeContext<'a> {
    min_content: f32,
    max_content: f32,
    inputs: &'a LayoutInput,
    available_space: AvailableSpace,
    horizontal: bool,
}

/// Resolve a cell's intrinsic width limits against the min/max-content border-box
/// measurements that the table column algorithm already computed.
fn resolve_intrinsic_limit(
    doc: &LayoutSession<'_>,
    node_id: usize,
    limit: Dimension,
    context: IntrinsicSizeContext<'_>,
) -> Option<f32> {
    let expanded = limit.expand();
    match expanded {
        ExpandedDimension::MinContent => Some(context.min_content),
        ExpandedDimension::MaxContent => Some(context.max_content),
        ExpandedDimension::FitContent
        | ExpandedDimension::FitContentPx(_)
        | ExpandedDimension::FitContentPercent(_)
        | ExpandedDimension::FitContentCalc(_) => {
            let basis = if context.horizontal {
                context.inputs.parent_size.width
            } else {
                context.inputs.parent_size.height
            };
            let fit_room = crate::layout::dispatch::fit_content_room(
                doc,
                node_id,
                expanded,
                basis,
                context.horizontal,
            )
            .or_else(|| match context.available_space {
                AvailableSpace::MinContent => Some(context.min_content),
                AvailableSpace::MaxContent => Some(context.max_content),
                AvailableSpace::Definite(room) => Some(room.max(0.0)),
            })?;
            Some(context.max_content.min(fit_room).max(context.min_content))
        }
        _ => None,
    }
}

fn constrain_intrinsic_sizes(
    doc: &LayoutSession<'_>,
    node_id: usize,
    min_limit: Dimension,
    max_limit: Dimension,
    context: IntrinsicSizeContext<'_>,
) -> (f32, f32) {
    let min = resolve_intrinsic_limit(doc, node_id, min_limit, context)
        .map_or(context.min_content, |limit| context.min_content.max(limit));
    let max = resolve_intrinsic_limit(doc, node_id, max_limit, context)
        .map_or(context.max_content, |limit| context.max_content.min(limit));
    (min, max.max(min))
}

/// The table's column track room, before adding a spanning cell's internal gaps.
fn table_column_available_space(inputs: &LayoutInput, insets_width: f32) -> AvailableSpace {
    if let Some(width) = inputs.known_dimensions.width {
        return AvailableSpace::Definite((width - insets_width).max(0.0));
    }
    match inputs.available_space.width {
        AvailableSpace::Definite(width) => {
            AvailableSpace::Definite((width - insets_width).max(0.0))
        }
        intrinsic => intrinsic,
    }
}

fn constrain_cell_intrinsic_widths(
    doc: &LayoutSession<'_>,
    cell_id: usize,
    limits: ContentLimits,
    min_content: f32,
    max_content: f32,
    inputs: &LayoutInput,
    available_space: AvailableSpace,
) -> (f32, f32) {
    let context = IntrinsicSizeContext {
        min_content,
        max_content,
        inputs,
        available_space,
        horizontal: true,
    };
    constrain_intrinsic_sizes(doc, cell_id, limits.min.width, limits.max.width, context)
}

/// What the column pass needs besides the grid and the room the tracks share.
struct ColumnPass {
    vertical_writing: bool,
    overlap_width: f32,
    table_layout: TableLayoutValue,
    specified_width: Option<f32>,
    caption_minimum: f32,
    wrapper_minimum: Option<f32>,
    wrapper_maximum: Option<f32>,
    inputs: LayoutInput,
    border_spacing_x: f32,
    /// The most that percentage columns may widen an auto-width table to, as
    /// an outer width: its `max-width`, or zero for a vertical table, which
    /// they do not widen. `None` sets no limit.
    percent_width_limit: Option<f32>,
    /// The table, when a max-content query of it can count the width its
    /// percentage columns ask for (see [`PercentWidening::max_content_of`]).
    max_content_of: Option<usize>,
    /// Whether a definite room widens the table (see
    /// [`PercentWidening::room_widens`]).
    room_widens: bool,
}

/// How the percentage columns of an auto-width table widen it.
#[derive(Clone, Copy)]
struct PercentWidening {
    /// The most that percentage columns may widen the table's grid to, net of
    /// the insets. `None` sets no limit.
    cap: Option<f32>,
    /// The table whose max-content width counts that widening where only
    /// blocks lie above it, or `None` where the max-content width is the
    /// columns' own widths. A box that shrinks to fit its content (an
    /// inline-block, a float, an absolutely positioned box, `width:
    /// fit-content` or `max-content`) counts a table child at the width its
    /// percentage columns ask for, as the table itself would lay out in a wide
    /// room. A flex or grid container or a table cell above the table, and the
    /// `max-content` keyword of the table itself, count the columns' own
    /// widths alone.
    max_content_of: Option<usize>,
    /// Whether that max-content width counts the widening whatever lies above
    /// the table. A `min-width` or `max-width` keyword that the table states
    /// itself does, in Chromium, when the table is laid out in a room: it is
    /// the table's own width that the keyword names, not a size that a flex or
    /// grid container asks it for. Only a flex row, which sizes its item by
    /// the plain total, leaves it out.
    through_containers: bool,
    /// Whether a definite room, offered to a table that states no width,
    /// widens it. It does not where a flex row measures the `fit-content`
    /// width of its item: that is the item's max-content width, capped by the
    /// room, and the widening is not part of it.
    room_widens: bool,
}

/// The width that stands in for an unbounded one when the percentage columns
/// of a table take the whole grid and another column still has content: no
/// width would be enough, and a parent that shrinks to fit clamps this to its
/// room. Chromium's finite fallback.
const UNBOUNDED_PERCENT_TABLE_WIDTH: f32 = 1_000_000.0;

/// Whether a table that a box shrinking to fit its content measures counts the
/// width its percentage columns ask for in its max-content width.
///
/// Chromium counts it in a chain of blocks, however deep, and leaves it out
/// once a flex container, a grid container or another table is anywhere above
/// the table: an inline-block in a flex item shrinks to the plain total of the
/// columns even where the item is far wider. A table that is an item itself
/// has such a container for a parent.
fn max_content_counts_percentages(doc: &LayoutSession<'_>, table_idx: usize) -> bool {
    let mut ancestor = doc.taffy_parent_of(table_idx);
    while let Some(node) = ancestor {
        if matches!(
            doc.nodes[node].formatting_context,
            FormattingContext::Flex | FormattingContext::Grid | FormattingContext::Table
        ) {
            return false;
        }
        ancestor = doc.taffy_parent_of(node);
    }
    true
}

/// The used size of a table with no rows or cells along one axis, from the size
/// it states or would shrink-wrap to. `maximum` caps it, but never below the
/// padding and border (`floor`), the extents that a table with rows keeps around
/// its tracks; `minimum` grows it and wins over the cap. Unlike `clamp_min_max`
/// in the main path, which only trims what `minimum` added, the cap applies to a
/// stated size too: an empty table has no tracks whose size it could cut into.
fn clamp_empty_table_size(
    size: f32,
    floor: f32,
    minimum: Option<f32>,
    maximum: Option<f32>,
) -> f32 {
    let capped = maximum.map_or(size, |maximum| size.min(f32_max_compat(maximum, floor)));
    minimum.map_or(capped, |minimum| f32_max_compat(capped, minimum))
}

fn apply_wrapper_width_bounds(width: f32, minimum: Option<f32>, maximum: Option<f32>) -> f32 {
    let width = minimum.map_or(width, |minimum| width.max(minimum));
    maximum.map_or(width, |maximum| width.min(maximum))
}

/// Column widths for `grid` by the automatic or fixed algorithm (CSS 2.1
/// §17.5.2). `insets_width` is the table width the tracks do not share:
/// padding, borders and spacing net of collapsed-line overlaps.
fn resolve_table_columns(
    doc: &mut LayoutSession<'_>,
    grid: &mut TableGrid,
    pass: &ColumnPass,
    insets_width: f32,
) -> ColumnSizing {
    let insets = Size {
        width: insets_width,
        height: 0.0,
    };
    // The `max-width` keyword of a table (`min-content` and the like) caps
    // the widening as a length does.
    let widening = PercentWidening {
        cap: [pass.percent_width_limit, pass.wrapper_maximum]
            .into_iter()
            .flatten()
            .reduce(f32::min)
            .map(|limit| f32_max_compat(limit - insets_width, 0.0)),
        max_content_of: pass.max_content_of,
        through_containers: false,
        room_widens: pass.room_widens,
    };
    if pass.table_layout != TableLayoutValue::Fixed {
        return resolve_column_widths(
            doc,
            grid,
            pass.inputs,
            insets,
            pass.border_spacing_x,
            widening,
            pass.vertical_writing,
        );
    }
    // Fixed with an indefinite (auto/percent-of-indefinite) table width
    // has no basis for the §17.5.2.1 distribution — fall back to auto.
    // Crucially the container width is NOT a substitute basis: a
    // fixed+auto table shrink-wraps like an auto table (WPT
    // table_grid_size_col_colspan), it does not fill its container.
    let avail = pass.specified_width.map(|width| {
        let width = apply_wrapper_width_bounds(
            width.max(pass.caption_minimum),
            pass.wrapper_minimum,
            pass.wrapper_maximum,
        );
        f32_max_compat(width - insets_width, 0.0)
    });
    let Some(avail) = avail else {
        return resolve_column_widths(
            doc,
            grid,
            pass.inputs,
            insets,
            pass.border_spacing_x,
            widening,
            pass.vertical_writing,
        );
    };
    let vertical_rows = pass.vertical_writing.then(|| {
        let column_space = table_column_available_space(&pass.inputs, insets_width);
        let cell_max =
            vertical_cell_widths(doc, grid, pass.inputs, column_space, pass.border_spacing_x);
        let floors = stated_row_widths(doc, grid);
        vertical_row_widths(grid, &cell_max, pass.border_spacing_x, &floors)
    });
    normalize_fixed_cells(doc, grid, avail, pass.border_spacing_x);
    ColumnSizing {
        widths: resolve_fixed_column_widths(grid, avail, pass.overlap_width),
        vertical_rows,
    }
}

fn normalize_fixed_cells(
    doc: &LayoutSession<'_>,
    grid: &mut TableGrid,
    avail: f32,
    border_spacing: f32,
) {
    for cell in &mut grid.cells {
        if cell.row != 0 {
            continue;
        }
        let style = doc.table_style(cell.node_id);
        cell.percent_border_padding = if cell.col_span == 1
            && matches!(style.size().width.expand(), ExpandedDimension::Percent(_))
            && style.box_sizing() == BoxSizing::ContentBox
        {
            let padding = style.padding().resolve_or_zero(Some(avail));
            let border = style.border().resolve_or_zero(Some(avail));
            padding.left + padding.right + border.left + border.right
        } else {
            0.0
        };
        if let ExpandedDimension::Length(width) = style.size().width.expand() {
            // A length sizes the cell's border box, held to the cell's
            // `max-width` first. A single percentage cell adds its edges
            // separately; a spanning percentage only contributes its share of
            // the net track width.
            let width = capped_by_max_width(&style, width);
            let padding = style.padding().resolve_or_zero(Some(avail));
            let border = style.border().resolve_or_zero(Some(avail));
            let cell_insets = padding.left + padding.right + border.left + border.right;
            let outer = if style.box_sizing() == BoxSizing::ContentBox {
                width + cell_insets
            } else {
                width.max(cell_insets)
            };
            let gaps = border_spacing * usize::from(cell.col_span).saturating_sub(1) as f32;
            cell.specified_width = Dimension::length((outer - gaps).max(0.0));
        }
        if let Some(minimum) = style.min_size().width.maybe_resolve(Some(avail)) {
            let padding = style.padding().resolve_or_zero(Some(avail));
            let border = style.border().resolve_or_zero(Some(avail));
            let cell_insets = padding.left + padding.right + border.left + border.right;
            let outer = if style.box_sizing() == BoxSizing::ContentBox {
                minimum + cell_insets
            } else {
                minimum.max(cell_insets)
            };
            let gaps = border_spacing * usize::from(cell.col_span).saturating_sub(1) as f32;
            cell.specified_min_width = Dimension::length((outer - gaps).max(0.0));
        }
    }
}

/// A `width` held to the `max-width` of the box `style` is of, which is in the
/// same box-sizing as the width.
fn capped_by_max_width(style: &LayoutStyleView<'_>, width: f32) -> f32 {
    resolve_dimension(style.max_size().width.into(), None)
        .map_or(width, |maximum| width.min(maximum))
}

/// The `width` a cell states, held within its own `min-width` and `max-width`
/// (the minimum wins).
fn within_cell_width_limits(doc: &LayoutSession<'_>, cell: usize, width: f32) -> f32 {
    let style = doc.table_style(cell);
    let capped = capped_by_max_width(&style, width);
    resolve_dimension(style.min_size().width.into(), None)
        .map_or(capped, |minimum| capped.max(minimum))
}

/// A cell's numeric minimum in the border-box space of its intrinsic measure.
fn cell_numeric_minimum(doc: &LayoutSession<'_>, cell: usize) -> Option<f32> {
    let style = doc.table_style(cell);
    let minimum = resolve_dimension(style.min_size().width.into(), None)?;
    let padding = style.padding().resolve_or_zero(None);
    let border = style.border().resolve_or_zero(None);
    let edges = padding.left + padding.right + border.left + border.right;
    Some(if style.box_sizing() == BoxSizing::ContentBox {
        minimum + edges
    } else {
        minimum.max(edges)
    })
}

// ---------------------------------------------------------------------------
// Column sizing — ported from Blitz L3 (table layout design)
// ---------------------------------------------------------------------------

/// Intrinsic physical widths before cells from different rows are combined.
fn vertical_cell_widths(
    doc: &mut LayoutSession<'_>,
    grid: &TableGrid,
    inputs: LayoutInput,
    column_space: AvailableSpace,
    spacing: f32,
) -> Vec<f32> {
    grid.cells
        .iter()
        .map(|cell| measure_cell_width(doc, cell, inputs, column_space, spacing, true).1)
        .collect()
}

fn measure_cell_width(
    doc: &mut LayoutSession<'_>,
    cell: &CellPlacement,
    inputs: LayoutInput,
    column_space: AvailableSpace,
    spacing: f32,
    vertical_writing: bool,
) -> (f32, f32) {
    let mut min_content = measure_cell_inline(
        doc,
        cell.node_id,
        AvailableSpace::MIN_CONTENT,
        SizingMode::InherentSize,
    );
    let mut max_content = measure_cell_inline(
        doc,
        cell.node_id,
        AvailableSpace::MAX_CONTENT,
        SizingMode::InherentSize,
    );
    if matches!(cell.specified_width.expand(), ExpandedDimension::Length(_)) {
        // The cell's own `width` made both measures that width. The
        // column still cannot be narrower than what the content cannot
        // break (CSS 2.1 17.5.2.2), so the width only sets how wide the
        // cell wants to be above that.
        let unbreakable = measure_cell_inline(
            doc,
            cell.node_id,
            AvailableSpace::MIN_CONTENT,
            SizingMode::ContentSize,
        );
        // Physical width is the block extent in a vertical table, where
        // the cell's stated extent still floors the table's width.
        min_content = if vertical_writing {
            min_content.max(unbreakable)
        } else {
            unbreakable.max(cell_numeric_minimum(doc, cell.node_id).unwrap_or(0.0))
        };
        max_content = max_content.max(unbreakable);
    }
    let cell_space = match column_space {
        AvailableSpace::Definite(room) => AvailableSpace::Definite(
            room + spacing * usize::from(cell.col_span).saturating_sub(1) as f32,
        ),
        intrinsic => intrinsic,
    };
    constrain_cell_intrinsic_widths(
        doc,
        cell.node_id,
        doc.nodes[cell.node_id].content_limits(),
        min_content,
        max_content,
        &inputs,
        cell_space,
    )
}

/// Columns and the independent block-axis rows measured for a vertical table.
struct ColumnSizing {
    widths: Vec<f32>,
    vertical_rows: Option<Vec<f32>>,
}

/// Mergeable width contributions from single-column cells, before allocation.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ColumnContribution {
    occupied: bool,
    minimum: f32,
    preferred: f32,
    percentage: f32,
    stated_length: Option<f32>,
}

impl ColumnContribution {
    fn merge(&mut self, other: Self) {
        self.occupied |= other.occupied;
        self.minimum = f32_max_compat(self.minimum, other.minimum);
        self.preferred = f32_max_compat(self.preferred, other.preferred);
        self.percentage = f32_max_compat(self.percentage, other.percentage);
        if let Some(length) = other.stated_length {
            self.stated_length = Some(f32_max_compat(self.stated_length.unwrap_or(0.0), length));
        }
    }

    fn preferred_width(self) -> f32 {
        self.stated_length.map_or(self.preferred, |length| {
            f32_max_compat(length, self.minimum)
        })
    }
}

/// Receives opaque glyph records from the measurement of a single table window.
/// Source identifiers are those of the original document. A recorder may skip
/// any record, for example when its storage budget is exhausted.
#[doc(hidden)]
pub trait TableGlyphRecorder: std::fmt::Debug + Send + Sync {
    /// Select source cells whose records the consumer will read. Return false
    /// for every other paragraph root, and when the record exceeds capacity.
    fn can_write(&self, source: usize, len: usize) -> bool;
    /// Retain a complete record for the source cell, if capacity still permits.
    fn write(&self, source: usize, record: &[u8]);
}

/// Intrinsic column measurements shared by windows of a single horizontal table.
#[derive(Clone, Debug, Default)]
pub struct TableColumnMeasurements {
    columns: std::sync::Arc<std::sync::Mutex<Vec<ColumnContribution>>>,
    pub(super) glyph_store: Option<std::sync::Arc<dyn TableGlyphRecorder>>,
}

#[derive(Clone, Debug)]
pub(crate) enum WindowColumns {
    Measure(TableColumnMeasurements),
    Apply(std::sync::Arc<[ColumnContribution]>),
}

impl TableColumnMeasurements {
    /// Collect column constraints during layout of a fresh single-table window.
    pub fn measure_window(&self, document: &mut crate::document::Document) {
        document.window_columns = Some(WindowColumns::Measure(self.clone()));
    }

    /// Collect column constraints and send reusable glyphs to this window's recorder.
    pub fn measure_window_with_recorder(
        &self,
        document: &mut crate::document::Document,
        recorder: std::sync::Arc<dyn TableGlyphRecorder>,
    ) {
        document.window_columns = Some(WindowColumns::Measure(Self {
            columns: self.columns.clone(),
            glyph_store: Some(recorder),
        }));
    }

    /// Finish the measurement pass and share its immutable columns across output windows.
    pub fn finish(self) -> MeasuredTableColumns {
        let columns = self.columns.lock().unwrap();
        MeasuredTableColumns {
            columns: columns.as_slice().into(),
        }
    }
}

/// Column constraints for the output windows of a measured single table.
#[derive(Clone, Debug)]
pub struct MeasuredTableColumns {
    columns: std::sync::Arc<[ColumnContribution]>,
}

impl MeasuredTableColumns {
    /// Sum of preferred column widths before distribution into the table box.
    pub fn preferred_width(&self) -> f32 {
        self.columns.iter().map(|column| column.preferred).sum()
    }

    /// Use the measured constraints during layout of a fresh single-table window.
    pub fn apply_to_window(&self, document: &mut crate::document::Document) {
        document.window_columns = Some(WindowColumns::Apply(self.columns.clone()));
    }
}

impl WindowColumns {
    fn combine(&self, columns: &mut [ColumnContribution]) {
        match self {
            Self::Measure(measurements) => {
                let mut measured = measurements.columns.lock().unwrap();
                if measured.len() < columns.len() {
                    measured.resize(columns.len(), ColumnContribution::default());
                }
                for (total, &column) in measured.iter_mut().zip(columns.iter()) {
                    total.merge(column);
                }
            }
            Self::Apply(measured) => {
                for (column, &total) in columns.iter_mut().zip(measured.iter()) {
                    column.merge(total);
                }
            }
        }
    }
}

fn resolve_column_widths(
    doc: &mut LayoutSession<'_>,
    grid: &TableGrid,
    inputs: LayoutInput,
    padding_border_size: Size<f32>,
    spacing: f32,
    widening: PercentWidening,
    vertical_writing: bool,
) -> ColumnSizing {
    #[cfg(test)]
    tests::COLUMN_RESOLUTIONS.with(|count| count.set(count.get() + 1));
    let n = grid.n_cols as usize;
    let column_space = table_column_available_space(&inputs, padding_border_size.width);
    let mut vertical_maxima = Vec::new();
    let mut spans = Vec::new();

    // (C.1) Aggregate colspan==1
    let mut contributions = vec![ColumnContribution::default(); n];
    let measured_columns = match &doc.document.window_columns {
        Some(WindowColumns::Apply(columns)) if !vertical_writing => columns.len(),
        _ => 0,
    };
    for (i, cell) in grid.cells.iter().enumerate() {
        // The document-wide pass already measured this cell and every other
        // single-column cell on this track, including rows outside this window.
        if cell.col_span == 1 && usize::from(cell.col_start) < measured_columns {
            continue;
        }
        #[cfg(test)]
        tests::AUTHORED_LENGTH_CELL_VISITS.with(|count| count.set(count.get() + 1));
        let (minimum, preferred) =
            measure_cell_width(doc, cell, inputs, column_space, spacing, vertical_writing);
        if vertical_writing {
            vertical_maxima.push(preferred);
        }
        if cell.col_span > 1 {
            spans.push((i, cell.col_start, cell.col_span, minimum, preferred));
            for column in contributions
                .iter_mut()
                .skip(usize::from(cell.col_start))
                .take(usize::from(cell.col_span))
            {
                column.occupied = true;
            }
        }
        let c = cell.col_start as usize;
        if cell.col_span == 1 && c < n {
            let width = cell.specified_width.expand();
            contributions[c].merge(ColumnContribution {
                occupied: true,
                minimum,
                preferred,
                percentage: if let ExpandedDimension::Percent(percent) = width {
                    percent
                } else {
                    0.0
                },
                stated_length: matches!(width, ExpandedDimension::Length(_)).then_some(preferred),
            });
        }
    }
    if let Some(window) = &doc.document.window_columns {
        window.combine(&mut contributions);
    }
    let mut col_min: Vec<_> = contributions.iter().map(|column| column.minimum).collect();
    let mut col_max: Vec<_> = contributions
        .iter()
        .map(|column| column.preferred_width())
        .collect();
    let mut col_pct: Vec<_> = contributions
        .iter()
        .map(|column| column.percentage)
        .collect();
    let mut authored_length: Vec<_> = contributions
        .iter()
        .map(|column| column.stated_length.is_some())
        .collect();
    let occupied: Vec<bool> = contributions.iter().map(|column| column.occupied).collect();
    drop(contributions);
    let mut col_min_full = col_min.clone();
    let mut col_max_full = col_max.clone();

    // A `<col>` percentage constrains its column from the start, before
    // the cells that span it ask for theirs. A column with no cells keeps
    // it too where the table merges unsized columns away, as Chromium
    // does: the table only kept the column for it. Elsewhere it is
    // indefinite for a column with no cells.
    let keeps_for_width = !grid.merged_columns.is_empty();
    for (c, sz) in grid.col_widths.iter().enumerate().take(n) {
        if let ExpandedDimension::Percent(percent) = sz.width.expand()
            && (occupied[c] || keeps_for_width)
        {
            col_pct[c] = f32_max_compat(col_pct[c], percent);
        }
    }

    // (C.2) colspan>1 cells (smallest span first). A spanning cell asks its
    // columns for its percentage, minimum and maximum width the way the table
    // asks them for its own width (CSS Tables 3, "width distribution
    // algorithm"): the percentage the columns do not state go to the ones that
    // state none, and the minimum and the maximum are then shared out as
    // widths of the spanned columns, a length-sized cell also growing columns
    // that state a length.
    spans.sort_by_key(|&(_, start, span, _, _)| (span, start));
    for (i, col_start, span, minimum, preferred) in spans {
        let s = col_start as usize;
        let e = (s + span as usize).min(n);
        if s >= e {
            continue;
        }
        // The spanned columns' separated gaps already give the cell room.
        let gaps = spacing * (e - s - 1) as f32;
        let cell = &grid.cells[i];
        if let ExpandedDimension::Percent(p) = cell.specified_width.expand() {
            // What the cell's percentage asks for beyond the percentages its
            // columns already state goes to the columns that state none, in
            // proportion to their max-content widths (equally when those are
            // all zero). When every spanned column states one, it adds
            // nothing.
            let cur_p: f32 = col_pct[s..e].iter().sum();
            let open: Vec<usize> = (s..e).filter(|&column| col_pct[column] <= 0.0).collect();
            if p > cur_p && !open.is_empty() {
                let weight: f32 = open.iter().map(|&column| col_max_full[column]).sum();
                for &column in &open {
                    let part = if weight > 0.0 {
                        col_max_full[column] / weight
                    } else {
                        1.0 / open.len() as f32
                    };
                    col_pct[column] += (p - cur_p) * part;
                }
            }
        }
        let minimums = distribute_columns_with_authored(
            (minimum - gaps).max(0.0),
            &col_min_full[s..e],
            &col_max_full[s..e],
            &col_pct[s..e],
            &authored_length[s..e],
            true,
        );
        for (column, minimum) in (s..e).zip(minimums) {
            col_min_full[column] = f32_max_compat(col_min_full[column], minimum);
        }
        // The maximum is shared out over the minimums just raised, and over the
        // maximums as they were: a column the minimum pushed past its maximum
        // is not lifted to it first, which is how Chromium's width table
        // behaves and lets the percentage column set a wider table.
        let maximums = distribute_columns_with_authored(
            (preferred - gaps).max(0.0),
            &col_min_full[s..e],
            &col_max_full[s..e],
            &col_pct[s..e],
            &authored_length[s..e],
            matches!(cell.specified_width.expand(), ExpandedDimension::Length(_)),
        );
        for (column, maximum) in (s..e).zip(maximums) {
            col_max_full[column] = f32_max_compat(
                f32_max_compat(col_max_full[column], col_min_full[column]),
                maximum,
            );
        }
    }

    // (C.3) Cell length preferences, shared by each column.
    let mut col_len: Vec<Option<f32>> = vec![None; n];
    for cell in &grid.cells {
        let c = cell.col_start as usize;
        if cell.col_span == 1
            && c < n
            && matches!(cell.specified_width.expand(), ExpandedDimension::Length(_))
            && col_len[c].is_none()
        {
            col_len[c] = resolve_dimension(cell.specified_width, None)
                .map(|width| within_cell_width_limits(doc, cell.node_id, width));
        }
    }
    for c in 0..n {
        if let Some(l) = col_len[c] {
            if vertical_writing {
                col_min[c] = f32_max_compat(col_min[c], l);
                col_min_full[c] = f32_max_compat(col_min_full[c], l);
            }
            col_max[c] = f32_max_compat(col_max[c], l);
            col_max_full[c] = f32_max_compat(col_max_full[c], l);
        }
    }
    // (C.3b) `<col>` authored sizing (CSS 2.1 §17.5.2.2): a definite
    // `width` sets the column's width and `min-width` raises it, also for a
    // column with no cells that the table kept (see `merged_columns`).
    // Chromium ignores `max-width` on columns, and so do we; a percentage
    // was taken above, and a percent or calc `min-width` is indefinite here.
    for (c, sz) in grid.col_widths.iter().enumerate() {
        if c >= n {
            break;
        }
        let mut floor = resolve_dimension(sz.min_width, None);
        if let Some(width) = resolve_dimension(sz.width, None) {
            authored_length[c] = true;
            floor = Some(floor.map_or(width, |minimum| f32_max_compat(minimum, width)));
        }
        if let Some(f) = floor {
            col_min[c] = f32_max_compat(col_min[c], f);
            col_max[c] = f32_max_compat(col_max[c], f);
            col_min_full[c] = f32_max_compat(col_min_full[c], f);
            col_max_full[c] = f32_max_compat(col_max_full[c], f);
        }
    }
    for i in 0..n {
        col_max[i] = f32_max_compat(col_max[i], col_min[i]);
        col_max_full[i] = f32_max_compat(col_max_full[i], col_min_full[i]);
    }

    // (C.4) Distribute - auto only (fixed deferred to Wave4)
    // The percentages add up to 100% at most: a column gets what the columns
    // before it left, and none once nothing is left.
    let col_pct = percent_shares_in_order(&col_pct);
    let insets = padding_border_size.width;
    let has_percent = col_pct.iter().any(|&share| share > 0.0);
    let widths = match inputs.known_dimensions.width {
        Some(w) => {
            let avail = f32_max_compat(w - insets, 0.0);
            distribute_columns_with_authored(
                avail,
                &col_min_full,
                &col_max_full,
                &col_pct,
                &authored_length,
                true,
            )
        }
        None => match inputs.available_space.width {
            AvailableSpace::MinContent => col_min_full,
            AvailableSpace::MaxContent => widening
                .max_content_of
                .filter(|&table| {
                    has_percent
                        && (widening.through_containers
                            || max_content_counts_percentages(doc, table))
                })
                .and_then(|_| {
                    // Only a box that shrinks to fit counts the width the
                    // percentage columns ask for, which a `max-width` still
                    // caps. It has no room to cap it by, so when no width is
                    // enough a large one stands in.
                    let limit = widening.cap.map_or(UNBOUNDED_PERCENT_TABLE_WIDTH, |cap| {
                        cap.min(UNBOUNDED_PERCENT_TABLE_WIDTH)
                    });
                    widened_percent_columns(
                        &col_min_full,
                        &col_max_full,
                        &col_pct,
                        &authored_length,
                        limit,
                    )
                })
                .unwrap_or(col_max_full),
            AvailableSpace::Definite(avail_w) => {
                let avail = f32_max_compat(avail_w - insets, 0.0);
                let natural: f32 = col_max_full.iter().sum();
                // Percentage columns can ask for more than the columns' own
                // max-content widths add up to. The room and a `max-width`
                // still cap that, but never below the natural total.
                let limit = avail.min(widening.cap.unwrap_or(f32::INFINITY));
                if let Some(widened) = (has_percent && widening.room_widens)
                    .then(|| {
                        widened_percent_columns(
                            &col_min_full,
                            &col_max_full,
                            &col_pct,
                            &authored_length,
                            limit,
                        )
                    })
                    .flatten()
                {
                    widened
                } else if natural <= avail {
                    col_max_full
                } else {
                    distribute_columns_with_authored(
                        avail,
                        &col_min_full,
                        &col_max_full,
                        &col_pct,
                        &authored_length,
                        true,
                    )
                }
            }
        },
    };
    ColumnSizing {
        widths,
        vertical_rows: vertical_writing.then(|| {
            let floors = stated_row_widths(doc, grid);
            vertical_row_widths(grid, &vertical_maxima, spacing, &floors)
        }),
    }
}

/// The column widths of a grid whose percentage columns ask for more than the
/// columns' own max-content widths add up to, within `limit`, or `None` when
/// they ask for no more (or the limit leaves no more). `min`, `max` and
/// `authored` are the columns' min-content and max-content widths and whether
/// each states a length; `pct` holds their percentages.
fn widened_percent_columns(
    min: &[f32],
    max: &[f32],
    pct: &[f32],
    authored: &[bool],
    limit: f32,
) -> Option<Vec<f32>> {
    let natural: f32 = max.iter().sum();
    let shares = percent_shares_in_order(pct);
    let widened = percent_columns_max_content_width(natural, max, &shares).min(limit);
    (widened > natural)
        .then(|| distribute_columns_with_authored(widened, min, max, &shares, authored, true))
}

/// The share of the grid each column gets when the percentages are taken in
/// column order: a column gets what is left of 100% at most, and none once
/// nothing is left.
fn percent_shares_in_order(pct: &[f32]) -> Vec<f32> {
    let mut left = 1.0f32;
    pct.iter()
        .map(|&share| {
            let taken = share.min(left).max(0.0);
            left -= taken;
            taken
        })
        .collect()
}

/// The width of a table grid with percentage columns that keeps every column at
/// its max-content width, which is `natural`, the columns' own max-content
/// total, when no percentage asks for more. `shares` are the columns' shares
/// from [`percent_shares_in_order`].
///
/// A percentage column of max-content width `m` and share `p` takes `m / p`
/// of the grid, and the other columns together need their max-content widths
/// out of what the percentages leave, so the grid is at least that sum over
/// `1 - total share` wide. When the shares take everything and the other
/// columns have content, no width is enough and the result is infinite. A
/// column whose share is gone counts with the columns that have none.
fn percent_columns_max_content_width(natural: f32, max: &[f32], shares: &[f32]) -> f32 {
    let mut width = natural;
    let mut other = 0.0f32;
    for (&max_content, &share) in max.iter().zip(shares) {
        if share > 0.0 {
            width = f32_max_compat(width, max_content / share);
        } else {
            other += max_content;
        }
    }
    if other > 0.0 {
        let left = 1.0 - shares.iter().sum::<f32>();
        width = if left > 0.0 {
            f32_max_compat(width, other / left)
        } else {
            f32::INFINITY
        };
    }
    width
}

/// The widths of the columns of an auto-layout table grid, or of the columns a
/// spanning cell covers, when they share `target` (CSS Tables 3, "width
/// distribution algorithm"). `min`, `max` and `pct` are the columns' minimum
/// and maximum widths and percentage shares, `authored` marks the columns that
/// state a length, and `target_is_constrained` whether a target that no
/// column can absorb may grow those.
///
/// Four widths are guessed for the grid: every column at its minimum; the
/// percentage columns at their share of `target`; the length columns at their
/// maximum too; and the auto columns at theirs. `target` lies between two of
/// them, and the columns whose width differs between the two grow in
/// proportion to that difference. Past the last, what is left goes to the auto
/// columns in proportion to their maximum widths, with none to the length
/// columns, with none to the percentage columns in proportion to their
/// shares.
fn distribute_columns_with_authored(
    target: f32,
    min: &[f32],
    max: &[f32],
    pct: &[f32],
    authored_length: &[bool],
    target_is_constrained: bool,
) -> Vec<f32> {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Percent,
        Fixed,
        Auto,
    }
    let n = min.len();
    let kind: Vec<Kind> = (0..n)
        .map(|i| {
            if pct[i] > 0.0 {
                Kind::Percent
            } else if authored_length[i] {
                Kind::Fixed
            } else {
                Kind::Auto
            }
        })
        .collect();
    let percent_size = |i: usize, space: f32| f32_max_compat(min[i], pct[i] * space);
    // The grid's width at each guess, and by how much the columns that grow
    // between it and the one before add up to.
    let mut guess = [0.0f32; 4];
    let mut increase = [0.0f32; 4];
    let (mut total_auto_max, mut total_fixed_max, mut total_percent) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        guess[0] += min[i];
        match kind[i] {
            Kind::Percent => {
                let size = percent_size(i, target);
                total_percent += pct[i];
                guess[1] += size;
                guess[2] += size;
                guess[3] += size;
                increase[1] += size - min[i];
            }
            Kind::Fixed => {
                total_fixed_max += max[i];
                guess[1] += min[i];
                guess[2] += max[i];
                guess[3] += max[i];
                increase[2] += max[i] - min[i];
            }
            Kind::Auto => {
                total_auto_max += max[i];
                guess[1] += min[i];
                guess[2] += min[i];
                guess[3] += max[i];
                increase[3] += max[i] - min[i];
            }
        }
    }
    let target = f32_max_compat(target, guess[0]);
    let count = |wanted: Kind| kind.iter().filter(|&&kind| kind == wanted).count() as f32;
    // Adds `room` to the columns of a kind in proportion to their `weight`,
    // or equally when they have none.
    let grow =
        |sizes: &mut [f32], wanted: Kind, room: f32, total: f32, weight: &dyn Fn(usize) -> f32| {
            for i in (0..n).filter(|&i| kind[i] == wanted) {
                sizes[i] += if total > 0.0 {
                    room * weight(i) / total
                } else {
                    room / count(wanted)
                };
            }
        };
    let mut sizes: Vec<f32> = vec![0.0; n];
    match (0..4).find(|&at| guess[at] >= target) {
        Some(0) => sizes.copy_from_slice(min),
        Some(1) => {
            sizes.copy_from_slice(min);
            grow(
                &mut sizes,
                Kind::Percent,
                target - guess[0],
                increase[1],
                &|i| percent_size(i, target) - min[i],
            );
        }
        Some(2) => {
            for i in 0..n {
                sizes[i] = if kind[i] == Kind::Percent {
                    percent_size(i, target)
                } else {
                    min[i]
                };
            }
            grow(
                &mut sizes,
                Kind::Fixed,
                target - guess[1],
                increase[2],
                &|i| max[i] - min[i],
            );
        }
        Some(_) => {
            // Where the guess is met exactly, the table is as wide as its
            // content asks, and the maximum widths are used as they are.
            let exact = (target - guess[3]).abs() < 0.001;
            for i in 0..n {
                sizes[i] = match kind[i] {
                    Kind::Percent => percent_size(i, target),
                    Kind::Fixed => max[i],
                    Kind::Auto if exact => max[i],
                    Kind::Auto => min[i],
                };
            }
            if !exact {
                grow(
                    &mut sizes,
                    Kind::Auto,
                    target - guess[2],
                    increase[3],
                    &|i| max[i] - min[i],
                );
            }
        }
        None => {
            let room = target - guess[3];
            if count(Kind::Auto) > 0.0 {
                for i in 0..n {
                    sizes[i] = match kind[i] {
                        Kind::Percent => percent_size(i, target),
                        Kind::Fixed | Kind::Auto => max[i],
                    };
                }
                grow(&mut sizes, Kind::Auto, room, total_auto_max, &|i| max[i]);
            } else if count(Kind::Fixed) > 0.0 && target_is_constrained {
                for i in 0..n {
                    sizes[i] = match kind[i] {
                        Kind::Percent => percent_size(i, target),
                        _ => max[i],
                    };
                }
                grow(&mut sizes, Kind::Fixed, room, total_fixed_max, &|i| max[i]);
            } else if count(Kind::Percent) > 0.0 {
                // Only the percentage columns are sized, and a length column
                // that the target may not grow is left for the caller to keep.
                for i in (0..n).filter(|&i| kind[i] == Kind::Percent) {
                    sizes[i] = percent_size(i, target);
                }
                grow(&mut sizes, Kind::Percent, room, total_percent, &|i| pct[i]);
            }
        }
    }
    sizes
}

/// Rows removed by `visibility: collapse` on the row or its row group (CSS
/// Tables 3, "Visibility-collapse rendering"). An anonymous row is marked by
/// its first cell and collapses only with the row group around it.
fn collapsed_rows(doc: &Document, grid: &TableGrid) -> Vec<bool> {
    grid.rows
        .iter()
        .map(|&row_id| {
            let row = &doc.nodes[row_id];
            // `display: contents` wrappers are transparent to the grid, so
            // the row group may sit further up.
            let group = doc
                .ancestors(row_id)
                .find(|&id| doc.nodes[id].display() != DisplayValue::Contents);
            let in_collapsed_group =
                group.is_some_and(|group| doc.nodes[group].collapses_table_rows);
            match row.display() {
                DisplayValue::TableRow => row.collapses_table_rows || in_collapsed_group,
                DisplayValue::TableCell => in_collapsed_group,
                _ => false,
            }
        })
        .collect()
}

/// The grid as it shows once `collapsed` rows are removed: later rows move
/// up, and each cell keeps only the rows of its span that remain.
fn without_collapsed_rows(grid: &TableGrid, collapsed: &[bool]) -> TableGrid {
    let mut shown_before = Vec::with_capacity(collapsed.len() + 1);
    let mut shown = 0u16;
    for &row_collapsed in collapsed {
        shown_before.push(shown);
        shown += u16::from(!row_collapsed);
    }
    shown_before.push(shown);
    let cells = grid
        .cells
        .iter()
        .filter_map(|cell| {
            let start = cell.row as usize;
            let end = (start + cell.row_span as usize).min(collapsed.len());
            let row_span = shown_before[end] - shown_before[start];
            (row_span > 0).then_some(CellPlacement {
                row: shown_before[start],
                row_span,
                ..*cell
            })
        })
        .collect();
    TableGrid {
        n_cols: grid.n_cols,
        rows: grid
            .rows
            .iter()
            .zip(collapsed)
            .filter(|(_, collapsed)| !**collapsed)
            .map(|(&row, _)| row)
            .collect(),
        cells,
        col_widths: grid.col_widths.clone(),
        merged_columns: grid.merged_columns.clone(),
    }
}

/// The grid as it shows once `collapsed` columns are removed: later columns
/// move left. With `keep_crossing`, each cell keeps only the columns of its
/// span that remain; without it, a cell spanning a collapsed column is left
/// out, so its content cannot widen the columns that stay.
fn without_collapsed_columns(
    grid: &TableGrid,
    collapsed: &[bool],
    keep_crossing: bool,
) -> TableGrid {
    let mut shown_before = Vec::with_capacity(collapsed.len() + 1);
    let mut shown = 0u16;
    for &column_collapsed in collapsed {
        shown_before.push(shown);
        shown += u16::from(!column_collapsed);
    }
    shown_before.push(shown);
    let cells = grid
        .cells
        .iter()
        .filter_map(|cell| {
            let start = cell.col_start as usize;
            let end = (start + cell.col_span as usize).min(collapsed.len());
            let col_span = shown_before[end] - shown_before[start];
            let crosses = usize::from(col_span) != end - start;
            (col_span > 0 && (keep_crossing || !crosses)).then_some(CellPlacement {
                col_start: shown_before[start],
                col_span,
                ..*cell
            })
        })
        .collect();
    TableGrid {
        n_cols: shown,
        rows: grid.rows.clone(),
        cells,
        col_widths: grid
            .col_widths
            .iter()
            .zip(collapsed)
            .filter(|(_, collapsed)| !**collapsed)
            .map(|(&sizing, _)| sizing)
            .collect(),
        merged_columns: grid.merged_columns.clone(),
    }
}

/// The block-end padding and border of a placed cell, resolved against the
/// width it was placed at. The edges the layout stores on a cell also hold the
/// room that aligning its content added, so they cannot stand in for these.
fn cell_block_end_edges(doc: &LayoutSession<'_>, cell: &CellPlacement) -> f32 {
    let width = doc.nodes[cell.node_id].layout.size.width;
    let style = doc.table_style(cell.node_id);
    let padding = style.padding().resolve_or_zero(Some(width));
    let border = style.border().resolve_or_zero(Some(width));
    padding.bottom + border.bottom
}

/// Grow `sizes` (row heights or column widths) until they sum to `target`,
/// skipping the tracks `hidden` marks: each grows in proportion to its
/// current size, or by an equal share when all are zero. Tracks are sized in
/// pre-overlap space, so the caller passes the outer-domain target
/// (`min_outer - distrib_insets` = `min_content + overlap`).
fn distribute_extra(sizes: &mut [f32], hidden: Option<&[bool]>, target: f32) {
    let is_hidden = |index: usize| hidden.and_then(|hidden| hidden.get(index)) == Some(&true);
    let n = (0..sizes.len()).filter(|&index| !is_hidden(index)).count();
    if n == 0 {
        return;
    }
    let current: f32 = sizes.iter().sum();
    if current >= target {
        return;
    }
    let extra = target - current;
    for (index, size) in sizes.iter_mut().enumerate() {
        if is_hidden(index) {
            continue;
        }
        *size += if current > 0.0 {
            extra * (*size) / current
        } else {
            extra / n as f32
        };
    }
}

/// A run of the table's rows that sit in one box: a row group, or the rows
/// that hang directly under the table.
struct RowGroup {
    rows: std::ops::Range<usize>,
    /// The first header group of the table, on top, or its first footer group,
    /// at the bottom: it keeps its height while a body group can take the
    /// extra.
    fixed: bool,
}

/// Gaps after each row, including each group's closing edge after collapse.
fn row_track_gaps(groups: &[RowGroup], hidden: &[bool], spacing: f32) -> Vec<f32> {
    let mut gaps = vec![0.0; hidden.len()];
    for group in groups {
        let mut seen_visible = false;
        for row in group.rows.clone() {
            if !hidden[row] {
                if seen_visible {
                    gaps[row - 1] = spacing;
                }
                seen_visible = true;
            }
        }
        gaps[group.rows.end - 1] = spacing;
    }
    gaps
}

/// Grow the row heights `sizes` until they sum to `target`, the way browsers
/// share a table's extra height (CSS 2.1 17.5.3 leaves it to the user agent):
/// the row groups share it first, in proportion to their heights (the rows and
/// the spacing between them) or equally when none has any, and each group
/// shares what it got among its rows as [`distribute_extra_to_rows`] does. The
/// first header group and the first footer group take no part while another
/// group can, since they keep the height of their rows.
///
/// A group's percentage rows resolve against that group's height. Rows in
/// `hidden` take no part, and a group with none left is left out.
fn distribute_extra_to_groups(
    sizes: &mut [f32],
    hidden: &[bool],
    authored: &[bool],
    percents: &[Option<f32>],
    groups: &[RowGroup],
    row_gap: f32,
    target: f32,
) {
    let extra = target - sizes.iter().sum::<f32>();
    if extra <= 0.0 {
        return;
    }
    // Each group with a row to show, with the spacing between those rows,
    // which belongs to its height.
    let shown: Vec<(&RowGroup, f32)> = groups
        .iter()
        .filter_map(|group| {
            let rows = group.rows.clone().filter(|&row| !hidden[row]).count();
            (rows > 0).then(|| (group, (rows - 1) as f32 * row_gap))
        })
        .collect();
    let any_open = shown.iter().any(|(group, _)| !group.fixed);
    let growing: Vec<(&RowGroup, f32, f32)> = shown
        .into_iter()
        .filter(|(group, _)| !any_open || !group.fixed)
        .map(|(group, spacing)| {
            let height = sizes[group.rows.clone()].iter().sum::<f32>() + spacing;
            (group, spacing, height)
        })
        .collect();
    let total: f32 = growing.iter().map(|&(_, _, height)| height).sum();
    for &(group, spacing, height) in &growing {
        let share = if total > 0.0 {
            extra * (height / total)
        } else {
            extra / growing.len() as f32
        };
        let rows = group.rows.clone();
        let group_target = sizes[rows.clone()].iter().sum::<f32>() + share;
        distribute_extra_to_rows(
            &mut sizes[rows.clone()],
            &hidden[rows.clone()],
            &authored[rows.clone()],
            &percents[rows],
            f32_max_compat(group_target + spacing, 0.0),
            group_target,
        );
    }
}

/// Grow the row heights `sizes` until they sum to `target`:
/// 1. The rows with a percentage height (`percents`, fractions of one) grow,
///    in order, to that share of `percent_base` while the extra lasts.
/// 2. The rows with neither a percentage nor an authored height (`authored`)
///    take the rest, in proportion to their heights or equally when none has
///    any, and the other rows keep theirs.
/// 3. Only when every shown row has a percentage or an authored height do they
///    all share the rest, as [`distribute_extra`] does.
///
/// Rows in `hidden` take no part.
fn distribute_extra_to_rows(
    sizes: &mut [f32],
    hidden: &[bool],
    authored: &[bool],
    percents: &[Option<f32>],
    percent_base: f32,
    target: f32,
) {
    let mut extra = target - sizes.iter().sum::<f32>();
    if extra <= 0.0 {
        return;
    }
    for (index, size) in sizes.iter_mut().enumerate() {
        if let Some(percent) = percents[index].filter(|_| !hidden[index]) {
            let grown = (percent * percent_base - *size).clamp(0.0, extra);
            *size += grown;
            extra -= grown;
        }
    }
    let takes = |index: usize| !hidden[index] && !authored[index] && percents[index].is_none();
    let takers = (0..sizes.len()).filter(|&index| takes(index)).count();
    if takers == 0 {
        distribute_extra(sizes, Some(hidden), target);
        return;
    }
    let taker_total: f32 = sizes
        .iter()
        .enumerate()
        .filter(|&(index, _)| takes(index))
        .map(|(_, &size)| size)
        .sum();
    for (index, size) in sizes.iter_mut().enumerate() {
        if takes(index) {
            *size += if taker_total > 0.0 {
                extra * (*size) / taker_total
            } else {
                extra / takers as f32
            };
        }
    }
}

// ---------------------------------------------------------------------------
// Row heights
// ---------------------------------------------------------------------------

/// The size along the block axis of each row's own box and of the cells
/// confined to it (their `height`, or their `width` in a vertical table, whose
/// rows run across the page), read with `read` and folded into one value per
/// row with `fold`. A cell that spans rows is left out.
fn fold_row_heights<T: Copy>(
    doc: &LayoutSession<'_>,
    grid: &TableGrid,
    vertical: bool,
    read: impl Fn(Dimension) -> T,
    fold: impl Fn(T, T) -> T,
) -> Vec<T> {
    let block_size = |node: usize| {
        let size = doc.table_style(node).size();
        read(if vertical { size.width } else { size.height })
    };
    let mut rows: Vec<T> = grid.rows.iter().map(|&row_id| block_size(row_id)).collect();
    for cell in &grid.cells {
        let start = cell.row as usize;
        let end = (start + cell.row_span as usize).min(rows.len());
        if end - start == 1 {
            rows[start] = fold(rows[start], block_size(cell.node_id));
        }
    }
    rows
}

/// The rows with an authored height: the row's own `height`, or the `height` of
/// a cell confined to it, is a length. A cell that spans rows does not make any
/// of them so.
fn authored_height_rows(doc: &LayoutSession<'_>, grid: &TableGrid, vertical: bool) -> Vec<bool> {
    fold_row_heights(
        doc,
        grid,
        vertical,
        |height| resolve_dimension(height, None).is_some(),
        |row, cell| row || cell,
    )
}

/// The percentage `height` of each row, as a fraction of one: the largest of
/// the row's own and those of the cells confined to it, as in Chromium. A cell
/// that spans rows does not count. A `calc()` that mixes a percentage with a
/// length is not a percentage here, and neither is a row without a `height`.
fn percent_height_rows(
    doc: &LayoutSession<'_>,
    grid: &TableGrid,
    vertical: bool,
) -> Vec<Option<f32>> {
    fold_row_heights(
        doc,
        grid,
        vertical,
        |height| match height.expand() {
            ExpandedDimension::Percent(percent) => Some(percent),
            _ => None,
        },
        |row, cell| match (row, cell) {
            (Some(row), Some(cell)) => Some(row.max(cell)),
            (row, cell) => row.or(cell),
        },
    )
}

/// The `width` each row of a vertical table states for itself, which is the
/// size of its block axis, or zero for a row that states none.
fn stated_row_widths(doc: &LayoutSession<'_>, grid: &TableGrid) -> Vec<f32> {
    grid.rows
        .iter()
        .map(|&row_id| {
            resolve_dimension(doc.table_style(row_id).size().width, None)
                .unwrap_or(0.0)
                .max(0.0)
        })
        .collect()
}

/// The row groups of `grid`: the runs of rows that share the box they sit in,
/// seen through `display: contents` wrappers. A row of cells with no row around
/// them is recorded by its first cell, whose box is the one that holds them.
fn row_groups(doc: &LayoutSession<'_>, table_idx: usize, grid: &TableGrid) -> Vec<RowGroup> {
    let mut groups: Vec<(Option<usize>, RowGroup)> = Vec::new();
    for (index, &row_id) in grid.rows.iter().enumerate() {
        let holder = doc
            .ancestors(row_id)
            .find(|&id| doc.nodes[id].display() != DisplayValue::Contents);
        match groups.last_mut() {
            Some((last, group)) if *last == holder => group.rows.end = index + 1,
            _ => groups.push((
                holder,
                RowGroup {
                    rows: index..index + 1,
                    fixed: false,
                },
            )),
        }
    }
    // The first header group and the first footer group among the table's own
    // children are the ones laid out on top and at the bottom.
    let first_with = |display: DisplayValue| {
        doc.nodes[table_idx]
            .children
            .iter()
            .copied()
            .find(|&child| doc.nodes[child].display() == display)
    };
    let sections = [
        first_with(DisplayValue::TableHeaderGroup),
        first_with(DisplayValue::TableFooterGroup),
    ];
    for (holder, group) in &mut groups {
        group.fixed = holder.is_some_and(|id| sections.contains(&Some(id)));
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

// An explicit vertical cell supplies no baseline for physical row heights.
// An anonymous cell can be owned by a row, whose writing mode alone does not
// justify excluding its content baseline. Keep its existing participation.
fn cell_contributes_horizontal_baseline(doc: &Document, cell: usize) -> bool {
    (doc.is_anonymous_cell(cell) || !table_writing_mode(doc, cell).is_vertical())
        && !matches!(
            doc.ifc_layout_node(cell)
                .expect("table cell layout view")
                .table_vertical_align,
            VerticalAlign::Top | VerticalAlign::Middle | VerticalAlign::Bottom
        )
}

// Baselines are relative to the border edge; a cell without a line uses
// its bottom content edge in the caller (CSS 2.2 section 17.5.3).
fn first_cell_baseline(doc: &LayoutSession<'_>, root: usize, content_top: f32) -> Option<f32> {
    let node = doc.ifc_layout_node(root).expect("table cell layout view");
    if matches!(
        node.display(),
        DisplayValue::Table | DisplayValue::InlineTable
    ) && !node.is_ifc_root()
    {
        // Captions are outside the grid and cannot supply its first row baseline.
        return node.table_first_baseline;
    }

    if let Some(baseline) = first_line_baseline(doc, root, content_top) {
        return Some(baseline);
    }
    let mut stack = Vec::new();
    for &child in node.children.iter().rev() {
        stack.push((child, doc.nodes[child].layout.location.y));
    }
    while let Some((id, y)) = stack.pop() {
        let node = doc.ifc_layout_node(id).unwrap();
        if !node.is_in_document()
            || node.is_display_none()
            || node.layout_position() == Position::Absolute
            || doc.table_style(id).float() != Float::None
        {
            continue;
        }
        if matches!(
            node.display(),
            DisplayValue::Table | DisplayValue::InlineTable
        ) && !node.is_ifc_root()
        {
            if let Some(baseline) = node.table_first_baseline {
                return Some(y + baseline);
            }
            continue;
        }
        let content_top = node.layout.padding.top + node.layout.border.top;
        if let Some(baseline) = first_line_baseline(doc, id, content_top) {
            return Some(y + baseline);
        }
        for &child in node.children.iter().rev() {
            stack.push((child, y + doc.nodes[child].layout.location.y));
        }
    }
    None
}

// The first baseline of a box that lays out lines, relative to its border
// edge. A block before line zero can supply the first qualifying line or
// table row, at any depth; later blocks must not displace the box's own first
// line.
fn first_line_baseline(doc: &LayoutSession<'_>, id: usize, content_top: f32) -> Option<f32> {
    let node = doc.ifc_layout_node(id).expect("table cell layout view");
    let lines = node.ifc.as_ref().and_then(|ifc| ifc.lines.as_ref())?;
    let baseline = super::ifc::flow::first_baseline(lines)?;
    for &(child, line) in &lines.block_line_starts {
        if line != 0 {
            continue;
        }
        let child_node = doc.ifc_layout_node(child).unwrap();
        let top = child_node.layout.padding.top + child_node.layout.border.top;
        let first = child_node
            .table_first_baseline
            .or_else(|| first_cell_baseline(doc, child, top));
        if let Some(first) = first {
            return Some(child_node.layout.location.y + first);
        }
    }
    Some(content_top + baseline)
}

fn resolve_row_heights(
    doc: &mut LayoutSession<'_>,
    grid: &mut TableGrid,
    column_widths: &[f32],
    spacing: (f32, f32),
    vertical_rows: Option<RowTrackView<'_>>,
) -> Result<Vec<f32>, raikiri_traits::LayoutError> {
    let mut row_heights = vec![0.0f32; grid.rows.len()];
    // The rows without an authored height stretch first when a spanning cell
    // is taller than the rows it spans.
    let fixed_rows = authored_height_rows(doc, grid, false);
    // Authored `height` on rows floors the row (CSS 2.1 §17.5.3; lengths
    // only — percentages need the table height, indefinite at this stage, and
    // are settled by `distribute_extra_to_rows` once it is known).
    // Anonymous-row markers reuse the first cell's id; flooring by a cell's
    // own height there is consistent with its content measure.
    // Vertical writing modes are NOT adjusted here: in vertical-rl the row's
    // block axis is horizontal, which this horizontal-centric engine does not
    // model (css/css-tables/paint/col-paint-vrl-rtl.html covers it and needs
    // full vertical-table support plus transform:rotate on its reference).
    for (r, &row_id) in grid.rows.iter().enumerate() {
        let h = doc.table_style(row_id).size().height;
        if let Some(height) = resolve_dimension(h, None) {
            row_heights[r] = f32_max_compat(row_heights[r], height);
        }
    }
    // Cells that span rows only grow the rows once every single-row cell has
    // had its say: what they lack depends on the heights of the rows below.
    let mut spanning = Vec::new();
    for cell in &mut grid.cells {
        let columns = cell_column_range(cell, column_widths.len())?;
        let cell_width = vertical_rows.map_or_else(
            || spanned_size(&column_widths[columns], spacing.0),
            |rows| rows.cell_width(cell),
        );
        let h = measure_cell(doc, cell, cell_width);
        let start = cell.row as usize;
        let end_row = (start + cell.row_span as usize).min(row_heights.len());
        if end_row - start > 1 {
            // The first spanned row must contain the cell's baseline
            // before the remaining span height is distributed (CSS 2.2 17.5.3).
            if cell.baseline_from_flow && cell_contributes_horizontal_baseline(doc, cell.node_id) {
                row_heights[start] = row_heights[start].max(cell.baseline);
            }
            spanning.push((start..end_row, h));
        } else {
            row_heights[start] = f32_max_compat(row_heights[start], h);
        }
    }
    // Shorter spans settle before the longer ones that cross them, and
    // among those ending in the same row the one starting last goes first.
    spanning.sort_by_key(|(rows, _)| (rows.end, std::cmp::Reverse(rows.start)));
    let mut starts_span = vec![false; grid.rows.len()];
    for (rows, _) in &spanning {
        starts_span[rows.start] = true;
    }
    for (rows, h) in spanning {
        let current = spanned_size(&row_heights[rows.clone()], spacing.1);
        if h > current {
            share_span_deficit(
                &mut row_heights[rows.clone()],
                &fixed_rows[rows.clone()],
                &starts_span[rows],
                h - current,
            );
        }
    }
    // Baseline-aligned cells can require more height than any individual
    // cell: the maximum ascent and descent need not belong to the same cell.
    let mut row_baselines = vec![0.0f32; grid.rows.len()];
    for cell in &grid.cells {
        if cell.baseline_from_flow && cell_contributes_horizontal_baseline(doc, cell.node_id) {
            let row = cell.row as usize;
            row_baselines[row] = row_baselines[row].max(cell.baseline);
        }
    }
    for cell in &grid.cells {
        if cell.row_span == 1
            && cell.baseline_from_flow
            && cell_contributes_horizontal_baseline(doc, cell.node_id)
        {
            let row = cell.row as usize;
            row_heights[row] =
                row_heights[row].max(row_baselines[row] + cell.natural_height - cell.baseline);
        }
    }
    Ok(row_heights)
}

/// Shares the height a spanning cell lacks among the `heights` of the rows it
/// spans, the way browsers do (CSS Tables 3 leaves it to the user agent):
///
/// 1. Equally among the later rows where another spanning cell starts
///    (`starts_span`), when there are any.
/// 2. Otherwise in proportion to the heights of the rows without an authored
///    height (`fixed`), when those have any height at all.
/// 3. Otherwise in proportion to the heights of all the rows.
/// 4. Otherwise to the last row.
fn share_span_deficit(heights: &mut [f32], fixed: &[bool], starts_span: &[bool], deficit: f32) {
    let anchored = starts_span.iter().skip(1).filter(|&&starts| starts).count();
    if anchored > 0 {
        let share = deficit / anchored as f32;
        for (height, &starts) in heights.iter_mut().zip(starts_span).skip(1) {
            if starts {
                *height += share;
            }
        }
        return;
    }
    let free_total: f32 = heights
        .iter()
        .zip(fixed)
        .filter(|&(_, &fixed)| !fixed)
        .map(|(&height, _)| height)
        .sum();
    // The rows without an authored height weigh first; when none of them has
    // any height, every row weighs by its own.
    let weigh_fixed = free_total <= 0.0;
    let total = if weigh_fixed {
        heights.iter().sum()
    } else {
        free_total
    };
    if total > 0.0 {
        for (height, &fixed) in heights.iter_mut().zip(fixed) {
            if weigh_fixed || !fixed {
                *height += deficit * *height / total;
            }
        }
    } else if let Some(last) = heights.last_mut() {
        *last += deficit;
    }
}

/// The cell's authored content height available to percentage-sized images.
fn cell_replaced_height_basis(
    doc: &LayoutSession<'_>,
    cell: usize,
    cell_width: f32,
) -> Option<f32> {
    let style = doc.table_style(cell);
    let height = resolve_dimension(style.size().height, None)?;
    let minimum = resolve_dimension(style.min_size().height.into(), None).unwrap_or(0.0);
    let maximum = resolve_dimension(style.max_size().height.into(), None).unwrap_or(f32::INFINITY);
    let height = height.min(maximum).max(minimum);
    let edges = (style.padding().resolve_or_zero(Some(cell_width))
        + style.border().resolve_or_zero(Some(cell_width)))
    .sum_axes()
    .height;
    Some(if style.box_sizing() == BoxSizing::BorderBox {
        (height - edges).max(0.0)
    } else {
        height
    })
}

/// Whether `dimension` is a percentage, or a `calc()` with a percentage in it.
fn is_percentage(dimension: Dimension) -> bool {
    match dimension.expand() {
        ExpandedDimension::Percent(_) => true,
        ExpandedDimension::Calc(calc) => calc.has_percentage(),
        _ => false,
    }
}

/// The in-flow children of `cell` that pass `keep`, whose heights can ask for
/// a percentage of the cell. A vertical cell has none.
fn cell_children_where(
    doc: &LayoutSession<'_>,
    cell: usize,
    keep: impl Fn(&LayoutSession<'_>, usize) -> bool,
) -> Vec<usize> {
    if table_writing_mode(doc, cell).is_vertical() {
        return Vec::new();
    }
    doc.ifc_layout_node(cell)
        .expect("table cell layout view")
        .children
        .iter()
        .copied()
        .filter(|&child| doc.nodes[child].layout_position() != Position::Absolute)
        .filter(|&child| keep(doc, child))
        .collect()
}

/// Whether `child` is a block-level box: a block, a flow-root or a list item,
/// a flex or grid container with block outer display, or a float.
fn is_block_level_child(doc: &LayoutSession<'_>, child: usize) -> bool {
    let display = doc.nodes[child].display();
    matches!(
        display,
        DisplayValue::Block | DisplayValue::FlowRoot | DisplayValue::ListItem
    ) || display.is_block_flex_or_grid_container()
        || doc.table_style(child).float().is_floated()
}

/// The children of `cell` that a row measure leaves out of the height of a
/// cell with a stated height: block-level boxes with a percentage `height`
/// that scroll in the block direction (`overflow-y: auto | scroll`). Such a box
/// asks its row for nothing beyond its margins, padding, border and
/// `min-height` length, so a scrollable box sized to its cell does not stretch
/// the cell to its own content, as in Chromium. A float, an inline-level box
/// or a box deeper in the cell is not left out, and neither is a replaced box
/// (see [`percentage_height_replaced_children`]) or any box in a cell without a
/// stated height.
fn restricted_scroller_children(doc: &LayoutSession<'_>, cell: usize) -> Vec<usize> {
    cell_children_where(doc, cell, |doc, child| {
        let style = doc.table_style(child);
        is_block_level_child(doc, child)
            && !style.float().is_floated()
            && !crate::paint_rules::is_replaced_element(doc.document, child)
            && style.overflow().y == Overflow::Scroll
            && is_percentage(style.size().height)
    })
}

/// The replaced children of `cell` with a percentage `height`, which take it of
/// the height the cell states even when the row is taller (see
/// [`cell_replaced_height_basis`]).
fn percentage_height_replaced_children(doc: &LayoutSession<'_>, cell: usize) -> Vec<usize> {
    cell_children_where(doc, cell, |doc, child| {
        crate::paint_rules::is_replaced_element(doc.document, child)
            && is_percentage(doc.table_style(child).size().height)
    })
}

/// Whether a child of `cell` that is not a replaced box asks for a percentage
/// of the cell's height with its `height`, `min-height` or `max-height`. Such
/// a box fills the row of a cell that states a height, also when its own
/// content set the row; a replaced box takes the stated height instead.
fn has_percentage_height_child(doc: &LayoutSession<'_>, cell: usize) -> bool {
    !cell_children_where(doc, cell, |doc, child| {
        let style = doc.table_style(child);
        !crate::paint_rules::is_replaced_element(doc.document, child)
            && (is_percentage(style.size().height)
                || is_percentage(style.min_size().height.into())
                || is_percentage(style.max_size().height.into()))
    })
    .is_empty()
}

/// A scoped `height` of `height` pixels for `child`.
fn child_height_override(
    doc: &LayoutSession<'_>,
    child: usize,
    height: f32,
) -> (
    crate::node::arena::BoxKey,
    raikiri_layout_style::OwnedPropertyOverride,
) {
    let key = doc.nodes.box_key(child).expect("child has a box key");
    let entry = raikiri_layout_style::OwnedPropertyOverride::length(
        raikiri_layout_style::LengthProperty::Height,
        raikiri_style::ComputedLengthPercentageOrAuto::Px(height.max(0.0)),
        true,
    )
    .expect("physical child height");
    (key, entry)
}

/// Lay `cell` out at `cell_width` with no definite height, and record what the
/// rows and the final placement need of it: the lines it can keep, its height
/// and its baseline. Returns the height it asks of its rows.
fn measure_cell(doc: &mut LayoutSession<'_>, cell: &mut CellPlacement, cell_width: f32) -> f32 {
    // Cell height floors the row rather than stretching the content used
    // for alignment. Preserve ordinary block border and margin sizing.
    let authored_height = doc.table_style(cell.node_id).size().height;
    let basis_depth = doc.context.table_cell_replaced_height_bases.len();
    if let Some(height) = cell_replaced_height_basis(doc, cell.node_id, cell_width) {
        doc.context
            .table_cell_replaced_height_bases
            .push((cell.node_id, height));
    }
    // The row pass measures the cell with an automatic height, yet a vertical
    // box in it still fits its lines in the height the cell states.
    let stated_room = if authored_height.is_auto() {
        None
    } else {
        cell_orthogonal_room(doc, cell.node_id, cell_width, None)
    };
    let measure = |doc: &mut LayoutSession<'_>| {
        #[cfg(test)]
        tests::cell_scope_tests::before_measure(doc, cell.node_id);
        layout_cell_contents(
            doc,
            cell.node_id,
            LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Horizontal,
                known_dimensions: Size {
                    width: Some(cell_width),
                    height: None,
                },
                parent_size: Size {
                    width: Some(cell_width),
                    height: None,
                },
                available_space: Size {
                    width: AvailableSpace::Definite(cell_width),
                    height: AvailableSpace::MAX_CONTENT,
                },
                known_dimensions_are_definite: Size {
                    width: true,
                    height: true,
                },
                vertical_margins_are_collapsible: Line::FALSE,
            },
            stated_room,
        )
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if authored_height.is_auto() {
            measure(doc)
        } else {
            let key = doc.nodes.box_key(cell.node_id).expect("cell has a box key");
            let entry = raikiri_layout_style::OwnedPropertyOverride::length(
                raikiri_layout_style::LengthProperty::Height,
                raikiri_style::ComputedLengthPercentageOrAuto::Auto,
                false,
            )
            .expect("physical cell height");
            let mut entries = vec![(key, entry)];
            // A cell that states a length height measures its scrollable
            // children with a percentage height as empty boxes.
            if resolve_dimension(authored_height, None).is_some() {
                for child in restricted_scroller_children(doc, cell.node_id) {
                    entries.push(child_height_override(doc, child, 0.0));
                }
            }
            doc.with_overrides(entries, |doc| {
                doc.table_layout_node_mut(cell.node_id).cache.clear();
                measure(doc)
            })
        }
    }));
    doc.context
        .table_cell_replaced_height_bases
        .truncate(basis_depth);
    if !authored_height.is_auto() {
        doc.table_layout_node_mut(cell.node_id).cache.clear();
    }
    let output = match result {
        Ok(output) => output,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    cell.row_pass = (authored_height.is_auto() && row_pass_is_final(doc, cell.node_id)).then_some(
        RowPassLayout {
            width: cell_width,
            scrollable_overflow_rect: output.scrollable_overflow_rect,
        },
    );
    cell.natural_height = output.size.height;
    let style = doc.table_style(cell.node_id);
    let padding = style.padding().resolve_or_zero(Some(cell_width));
    let border = style.border().resolve_or_zero(Some(cell_width));
    let authored_height = resolve_dimension(style.size().height, None).map_or(0.0, |height| {
        if style.box_sizing() == BoxSizing::ContentBox {
            height + padding.top + padding.bottom + border.top + border.bottom
        } else {
            height
        }
    });
    let h = output.size.height.max(authored_height);
    cell.measured_height = h;
    let baseline = first_cell_baseline(doc, cell.node_id, padding.top + border.top);
    cell.baseline =
        baseline.unwrap_or((output.size.height - padding.bottom - border.bottom).max(0.0));
    let block_edges = padding.top + padding.bottom + border.top + border.bottom;
    // A tolerance, since an empty cell's height is the same edges summed in
    // another order.
    cell.baseline_from_flow = baseline.is_some() || output.size.height > block_edges + 1e-3;
    h
}

// ---------------------------------------------------------------------------
// Positioning
// ---------------------------------------------------------------------------

/// The size a cell spanning `tracks` covers in the separated borders
/// model: the tracks plus the `spacing` gaps between them.
fn spanned_size(tracks: &[f32], spacing: f32) -> f32 {
    tracks.iter().sum::<f32>() + spacing * tracks.len().saturating_sub(1) as f32
}

/// Cumulative track origins from sizes minus collapsed-line overlaps.
///
/// `origins.len() == sizes.len() + 1`, `origins[0] == origin`, and
/// `origins[i + 1] - origins[i] == sizes[i] - overlaps[i]` where
/// `overlaps[i]` is the collapsed line between track `i` and `i + 1`.
/// The separated borders model passes the negated `border-spacing` instead,
/// so adjoining tracks move apart by the gap. In the collapsing model a
/// cell spanning tracks `i..j` covers `origins[j] - origins[i]` — interior
/// collapsed lines are absorbed into the spanning cell rather than
/// double-counted.
fn track_origins(sizes: &[f32], overlaps: &[f32], origin: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; sizes.len() + 1];
    out[0] = origin;
    for i in 0..sizes.len() {
        let ov = overlaps.get(i).copied().unwrap_or(0.0);
        out[i + 1] = out[i] + sizes[i] - ov;
    }
    out
}

/// Whether a cell's row-height layout is already its final content layout.
///
/// A horizontal inline formatting context with no boxes of its own (floats,
/// atomic inlines, positioned children) breaks its lines at its width alone:
/// the definite row height only changes the box, which the placement sets
/// directly. Block content can depend on the height (percentage heights), so
/// it is laid out again.
fn row_pass_is_final(doc: &Document, cell_id: usize) -> bool {
    is_plain_paragraph_cell(doc, cell_id)
        && doc
            .ifc_layout_node(cell_id)
            .and_then(|node| node.ifc.as_ref())
            .is_some_and(|root| root.lines.is_some())
}

/// Whether a cell's content is one horizontal paragraph with no boxes of its
/// own, whose lines depend on nothing but the cell's width.
fn is_plain_paragraph_cell(doc: &Document, cell_id: usize) -> bool {
    let node = doc
        .ifc_layout_node(cell_id)
        .expect("table cell layout view");
    node.is_ifc_root()
        && !node.is_multicol_container()
        && node.ifc.as_ref().is_some_and(|root| {
            root.writing_mode == shodo::geometry::WritingMode::HorizontalTb
                && root.boxes.is_empty()
                && root.generated_blocks.is_empty()
        })
}

/// The final border-box extent that horizontal cell contents align within.
/// Block flow publishes its existing alignment size; an unfragmented IFC
/// keeps the actual line extent even when its caller fixed the cell height.
fn horizontal_cell_alignment_height(
    doc: &LayoutSession<'_>,
    cell: usize,
    width: f32,
) -> Option<f32> {
    let node = doc.ifc_layout_node(cell)?;
    if let Some(height) = node.auto_block_size {
        return Some(height);
    }
    let root = node.ifc.as_ref()?;
    if root.writing_mode != shodo::geometry::WritingMode::HorizontalTb
        || node.is_multicol_container()
        || root.multicol_fragments.is_some()
    {
        return None;
    }
    let lines = root.lines.as_ref()?;
    if lines.fragmentainer_line_ranges.is_some() {
        return None;
    }
    let style = doc.table_style(cell);
    let padding = style.padding().resolve_or_zero(Some(width));
    let border = style.border().resolve_or_zero(Some(width));
    Some(lines.height + padding.top + padding.bottom + border.top + border.bottom)
}

/// Lay out a cell after its width has been assigned. A horizontal cell's
/// maximum height constrains intrinsic width probes, but does not cap its
/// row's content or the height the row gives its children. A vertical cell
/// keeps its maximum height to constrain inline text wrapping. Descendant
/// limits still apply.
///
/// `room` is the height a vertical box in the cell fits its lines in, when
/// the cell gives one (see [`cell_orthogonal_room`]).
fn layout_cell_contents(
    doc: &mut LayoutSession<'_>,
    cell: usize,
    inputs: LayoutInput,
    room: Option<f32>,
) -> LayoutOutput {
    let Some(room) = room else {
        return layout_capped_cell_contents(doc, cell, inputs);
    };
    doc.context.table_cell_orthogonal_rooms.push((cell, room));
    let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        layout_capped_cell_contents(doc, cell, inputs)
    }));
    doc.context.table_cell_orthogonal_rooms.pop();
    output.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// The content height that a horizontal cell which states a length `height`
/// makes definite for a vertical box in it to fit its lines in (CSS Writing
/// Modes 4 §7.3.1): the height of its row, `stretched_height`, when the row
/// stretches it past its content, else the one it states. Its `max-height`
/// does not lower it, as in Chromium. A cell
/// without such a height leaves the height open however far its row stretches
/// it, and a vertical cell lays its content out on its own axes: `None`.
fn cell_orthogonal_room(
    doc: &LayoutSession<'_>,
    cell: usize,
    cell_width: f32,
    stretched_height: Option<f32>,
) -> Option<f32> {
    if table_writing_mode(doc, cell).is_vertical() {
        return None;
    }
    let style = doc.table_style(cell);
    let stated = resolve_dimension(style.size().height, None)?;
    let edges = (style.padding().resolve_or_zero(Some(cell_width))
        + style.border().resolve_or_zero(Some(cell_width)))
    .sum_axes()
    .height;
    let content = match stretched_height {
        Some(height) => height - edges,
        None if style.box_sizing() == BoxSizing::ContentBox => stated,
        None => stated - edges,
    };
    Some(content.max(0.0))
}

/// [`layout_cell_contents`] past the room it records: the layout of a cell
/// with a `max-height`, which is dropped from its style and recorded instead.
fn layout_capped_cell_contents(
    doc: &mut LayoutSession<'_>,
    cell: usize,
    inputs: LayoutInput,
) -> LayoutOutput {
    if table_writing_mode(doc, cell).is_vertical()
        || doc.physical_style(cell).max_size().height.is_auto()
    {
        return doc.compute_child_layout(NodeId::from(cell), inputs);
    }
    let key = doc.nodes.box_key(cell).expect("cell has a box key");
    let entry = raikiri_layout_style::OwnedPropertyOverride::length(
        raikiri_layout_style::LengthProperty::MaxHeight,
        raikiri_style::ComputedLengthPercentageOrAuto::Auto,
        false,
    )
    .expect("physical cell maximum height");
    // The limit no longer reaches the cell's style, yet a vertical box in the
    // cell still fits its lines in the height the limit leaves (CSS Writing
    // Modes 4 §7.3.1), so the box reads the limit from here.
    let cap = max_height_cap(doc, cell);
    let capped = cap.map(|cap| (cell, cap));
    doc.context.table_cell_max_height_caps.extend(capped);
    let output = doc.with_overrides(vec![(key, entry)], |doc| {
        doc.compute_child_layout(NodeId::from(cell), inputs)
    });
    if capped.is_some() {
        doc.context.table_cell_max_height_caps.pop();
    }
    output
}

struct CellPlacementTracks<'a> {
    column_widths: &'a [f32],
    column_gaps: &'a [f32],
    collapsed_columns: &'a [bool],
    row_heights: &'a [f32],
    row_gaps: &'a [f32],
    collapsed_rows: &'a [bool],
    column_origins: &'a [f32],
    row_origins: &'a [f32],
    row_spacing: f32,
    /// The physical span of the columns of a table whose columns run from
    /// right to left: a cell sits where the mirror image of its column span
    /// across that span puts it.
    mirrored_columns: Option<(f32, f32)>,
    vertical_writing: bool,
    vertical_rows: Option<RowTrackView<'a>>,
    /// The table states its own height, so the height of a cell is definite
    /// for the percentage heights of the cell's children. A vertical table
    /// keeps the height definite whatever it states.
    height_is_definite: bool,
    /// A resolved stretch reflows percentage descendants only in a cell
    /// whose final block size grew beyond its measured natural size.
    stretch_height_is_resolved: bool,
}

fn place_cells(
    doc: &mut LayoutSession<'_>,
    grid: &mut TableGrid,
    tracks: CellPlacementTracks<'_>,
    oof_candidates: &mut OofCandidates,
) -> Result<Vec<(usize, OofCandidates)>, raikiri_traits::LayoutError> {
    let CellPlacementTracks {
        column_widths,
        column_gaps: col_gaps,
        collapsed_columns: collapsed_cols,
        row_heights,
        row_gaps,
        collapsed_rows,
        column_origins: col_x,
        row_origins: row_y,
        row_spacing,
        mirrored_columns,
        vertical_writing,
        vertical_rows,
        height_is_definite,
        stretch_height_is_resolved,
    } = tracks;
    // A cell belongs to the row it starts in. One starting in a collapsed row
    // has no block extent, so it sets no baseline for the rows it spans.
    let mut cell_candidates = Vec::new();
    let mut spanned_rows = spanned_rows::SpannedRows::new(collapsed_rows, row_heights, row_gaps);
    let mut row_baselines = vec![0.0f32; row_heights.len()];
    for cell in &grid.cells {
        let row = cell.row as usize;
        if !collapsed_rows[row]
            && cell.baseline_from_flow
            && cell_contributes_horizontal_baseline(doc, cell.node_id)
        {
            row_baselines[row] = row_baselines[row].max(cell.baseline);
        }
    }
    for (order, cell) in grid.cells.iter_mut().enumerate() {
        let columns = cell_column_range(cell, column_widths.len())?;
        let span_end = (cell.row as usize + cell.row_span as usize).min(row_heights.len());
        // A cell spanning collapsed rows shrinks to the rows that remain and
        // clips its contents; with none left it has no block extent (CSS
        // Tables 3, "Visibility-collapse cell rendering"). A cell that starts
        // in a collapsed row departs from that on purpose: Chromium keeps it
        // in the row it belongs to, with no extent even when later rows of
        // its span remain.
        let spanned = cell.row as usize..span_end;
        let first_kept = (!spanned.is_empty() && !collapsed_rows[cell.row as usize])
            .then_some(cell.row as usize);
        let (start_row, end_row) = match first_kept {
            Some(first) => (
                first,
                spanned_rows.last_kept(spanned.clone()).unwrap_or(first) + 1,
            ),
            None => (cell.row as usize, cell.row as usize),
        };
        let spans_collapsed_row = spanned_rows.any_collapsed(spanned);
        // The same holds across columns: the cell keeps the columns that
        // remain, and none of its width when they all collapse.
        let mut shown_columns = columns.clone().filter(|&column| !collapsed_cols[column]);
        let first_shown_column = shown_columns.next();
        let (start_col, end_col) = match first_shown_column {
            Some(first) => (first, shown_columns.next_back().unwrap_or(first) + 1),
            None => (columns.start, columns.start),
        };
        let spans_collapsed_column = collapsed_cols[columns.clone()]
            .iter()
            .any(|collapsed| *collapsed);
        doc.nodes[cell.node_id].clips_collapsed_table_span =
            spans_collapsed_row || spans_collapsed_column;
        let cell_x = *col_x.get(start_col).ok_or_else(table_column_error)?;
        let cell_y = row_y[start_row];
        // Full spanned widths — origins already net out the collapsed
        // overlaps for *positioning*; shrinking the box by the overlap as
        // well would double-count the absorbed line. Separated borders add
        // the spanned gaps instead, matching the origin differences.
        let cell_width = vertical_rows.map_or_else(
            || {
                column_widths[start_col..end_col].iter().sum::<f32>()
                    + col_gaps[start_col..end_col.saturating_sub(1).max(start_col)]
                        .iter()
                        .sum::<f32>()
            },
            |rows| rows.cell_width(cell),
        );
        let cell_x =
            mirrored_columns.map_or(cell_x, |(start, end)| start + end - cell_x - cell_width);
        let cell_height = spanned_rows.height(start_row..end_row)
            + spanned_rows.nonzero_gaps(start_row..end_row.saturating_sub(1).max(start_row)) as f32
                * row_spacing;
        // Final layout for cell contents with definite size. A cell whose
        // content does not depend on its height keeps its row-pass lines.
        let reused = cell
            .row_pass
            .filter(|pass| pass.width == cell_width)
            .map(|pass| pass.scrollable_overflow_rect);
        let mut resolved_natural_height = None;
        let (scrollable_overflow_rect, mut child_candidates, laid_out_definite) =
            if let Some(rect) = reused {
                (rect, OofCandidates::new(), None)
            } else {
                // A row-derived height resolves percentage and stretch children
                // only when it adds room beyond the cell's natural content, or
                // when the cell states a height itself (see below). Vertical
                // tables retain their inline-axis basis, which final column
                // placement can change later. Summing fractional row tracks
                // can add roundoff to a span whose content has not gained any
                // independent room.
                let grew = cell_height > cell.natural_height + SAME_EDGE_TOLERANCE;
                let table_height_is_definite = vertical_writing
                    || ((height_is_definite || stretch_height_is_resolved) && grew);
                let cell_has_authored_height =
                    resolve_dimension(doc.table_style(cell.node_id).size().height, None).is_some();
                // A cell that states a height gives the boxes in it that ask for
                // a percentage of it the row height as that basis, also when
                // its own content set that height: a box that asked for a
                // percentage of the stated height meanwhile (see
                // `restricted_scroller_children`) or that took its content
                // height for it fills the row, which Chromium does too. A cell
                // without a stated height leaves them auto, as the row is not a
                // height it was given. A replaced box keeps taking its share of
                // the stated height (see below).
                let feeds_row_height =
                    cell_has_authored_height && has_percentage_height_child(doc, cell.node_id);
                let cell_height_is_definite = table_height_is_definite
                    || (cell_has_authored_height && (grew || feeds_row_height));
                let has_left_out_scrollers = cell_has_authored_height
                    && !restricted_scroller_children(doc, cell.node_id).is_empty();
                // Only the layout of this pass may leave the height the content
                // has: a cached one, or a cell that is not a block container,
                // leaves none, and the height measured before stands.
                doc.nodes[cell.node_id].auto_block_size = None;
                // Replaced boxes in the cell keep taking their percentage of the
                // height the cell states, as in the row measure: a descendant
                // through the basis stack, a child of the cell by a length.
                let stated_basis = cell_has_authored_height
                    .then(|| cell_replaced_height_basis(doc, cell.node_id, cell_width))
                    .flatten();
                let basis_depth = doc.context.table_cell_replaced_height_bases.len();
                let mut replaced_heights = Vec::new();
                if let Some(basis) = stated_basis {
                    doc.context
                        .table_cell_replaced_height_bases
                        .push((cell.node_id, basis));
                    replaced_heights.extend(
                        percentage_height_replaced_children(doc, cell.node_id)
                            .into_iter()
                            .filter_map(|child| {
                                let style = doc.table_style(child);
                                let height = resolve_dimension(style.size().height, Some(basis))?;
                                Some(child_height_override(doc, child, height))
                            }),
                    );
                }
                let room = cell_orthogonal_room(
                    doc,
                    cell.node_id,
                    cell_width,
                    grew.then_some(cell_height),
                );
                let lay_out = |doc: &mut LayoutSession<'_>| {
                    layout_cell_contents(
                        doc,
                        cell.node_id,
                        LayoutInput {
                            run_mode: RunMode::PerformLayout,
                            sizing_mode: SizingMode::InherentSize,
                            axis: RequestedAxis::Horizontal,
                            known_dimensions: Size {
                                width: Some(cell_width),
                                height: Some(cell_height),
                            },
                            parent_size: Size {
                                width: Some(cell_width),
                                height: table_height_is_definite.then_some(cell_height),
                            },
                            available_space: Size {
                                width: AvailableSpace::Definite(cell_width),
                                height: AvailableSpace::Definite(cell_height),
                            },
                            known_dimensions_are_definite: Size {
                                width: true,
                                height: cell_height_is_definite,
                            },
                            vertical_margins_are_collapsible: Line::FALSE,
                        },
                        room,
                    )
                };
                let output = if replaced_heights.is_empty() {
                    lay_out(doc)
                } else {
                    doc.with_overrides(replaced_heights, lay_out)
                };
                doc.context
                    .table_cell_replaced_height_bases
                    .truncate(basis_depth);
                // The height the content has now that the row height made a
                // percentage height of a child definite, which the alignment
                // below follows.
                let aligned_by_its_end = matches!(
                    doc.ifc_layout_node(cell.node_id)
                        .expect("table cell layout view")
                        .table_vertical_align,
                    VerticalAlign::Middle | VerticalAlign::Bottom
                );
                // An authored cell height remains an independent basis even
                // when its contents determined the row's final height.
                resolved_natural_height = ((cell_height_is_definite || cell_has_authored_height)
                    && (aligned_by_its_end || has_left_out_scrollers))
                    .then(|| horizontal_cell_alignment_height(doc, cell.node_id, cell_width))
                    .flatten();
                (
                    output.scrollable_overflow_rect,
                    output.oof_candidates,
                    Some((table_height_is_definite, cell_height_is_definite)),
                )
            };
        child_candidates.translate(Point {
            x: cell_x,
            y: cell_y,
        });
        // A cell laid out by the inline engine has no child layouts: its
        // lines are drawn from its content box, which its own border and
        // padding (as the engine measured them) place inside the cell.
        let (mut padding, mut border) = {
            let style = doc.table_style(cell.node_id);
            (
                style.padding().resolve_or_zero(Some(cell_width)),
                style.border().resolve_or_zero(Some(cell_width)),
            )
        };
        let cell_writing_mode = table_writing_mode(doc, cell.node_id);
        let vertical_cell = cell_writing_mode.is_vertical();
        let collapsed_empty = first_kept.is_none()
            || cell_height == 0.0
                && doc
                    .ifc_layout_node(cell.node_id)
                    .expect("table cell layout view")
                    .hides_empty_table_cell;
        if collapsed_empty {
            // Hidden empty rows have no block extent, including the cell's
            // otherwise retained padding/border. Keep the zero content box
            // valid without resetting its positioned out-of-flow subtree.
            padding.top = 0.0;
            padding.bottom = 0.0;
            border.top = 0.0;
            border.bottom = 0.0;
        }
        if first_shown_column.is_none() {
            // Likewise a cell in collapsed columns has no inline extent.
            padding.left = 0.0;
            padding.right = 0.0;
            border.left = 0.0;
            border.right = 0.0;
        }
        let extra = if vertical_cell {
            0.0
        } else {
            (cell_height - resolved_natural_height.unwrap_or(cell.natural_height)).max(0.0)
        };
        let shift = match doc
            .ifc_layout_node(cell.node_id)
            .expect("table cell layout view")
            .table_vertical_align
        {
            _ if collapsed_empty => 0.0,
            VerticalAlign::Top => 0.0,
            VerticalAlign::Middle => extra / 2.0,
            VerticalAlign::Bottom => extra,
            _ if !vertical_cell => {
                let shift = (row_baselines[start_row] - cell.baseline).max(0.0);
                // The row's baseline does not account for a cell without
                // anything in flow, so aligning it by one must not push it
                // past its row.
                if cell.baseline_from_flow {
                    shift
                } else {
                    shift.min(extra)
                }
            }
            _ => 0.0,
        };
        cell.alignment = (!collapsed_empty && !vertical_cell).then(|| BlockAlignment {
            height: cell_height,
            natural: resolved_natural_height.unwrap_or(cell.natural_height),
            shift,
            laid_out_definite,
        });
        // Retained candidates start before alignment, just like the flow.
        // The final pass later applies only the change of this initial shift.
        if vertical_writing && !child_candidates.is_empty() {
            child_candidates.translate(Point { x: 0.0, y: shift });
            cell_candidates.push((cell.node_id, child_candidates));
        } else {
            oof_candidates.append(&mut child_candidates);
        }
        padding.top += shift;
        padding.bottom += (extra - shift).max(0.0);
        for child in doc
            .ifc_layout_node(cell.node_id)
            .expect("table cell layout view")
            .children
            .clone()
        {
            if doc.nodes[child].layout_position() != Position::Absolute {
                let node = &doc.nodes[child];
                let mut child_layout = node.layout;
                // The paragraph writes new bounds for inline elements, but
                // leaves its text nodes at the previous pass's alignment.
                if node.kind() == raikiri_traits::NodeKind::Text && node.in_ifc_subtree() {
                    child_layout.location.y = shift;
                } else {
                    child_layout.location.y += shift;
                }
                doc.store_layout(child, &child_layout);
            }
        }
        let mut layout = BoxLayout {
            order: order as u32,
            location: Point {
                x: cell_x,
                y: cell_y,
            },
            size: Size {
                width: cell_width,
                height: cell_height,
            },
            scrollable_overflow_rect,
            scrollbar_size: Size::ZERO,
            padding,
            border,
            margin: Edges::ZERO,
        };
        if vertical_cell && !vertical_writing && !collapsed_empty && first_shown_column.is_some() {
            // A vertical cell in a horizontal table aligns its content on the
            // block axis of the cell, the physical width, not on the height
            // of the row. A vertical table lays its cells out again at its own
            // size, and aligns them the same way afterwards.
            align_vertical_cell_on_block_axis(
                doc,
                cell.node_id,
                cell_writing_mode,
                cell_width,
                &mut layout,
            );
        }
        cell.resolved = Some(layout);
        doc.store_layout(cell.node_id, &layout);
        if doc.is_anonymous_cell(cell.node_id) {
            let root = doc
                .ifc_layout_node(cell.node_id)
                .expect("anonymous cell layout view");
            let children = if root.is_ifc_root() {
                root.ifc_boxes()
            } else {
                root.children.clone()
            };
            for child in children {
                doc.nodes[child].layout.location.x += cell_x;
                doc.nodes[child].layout.location.y += cell_y;
            }
        }
    }
    Ok(cell_candidates)
}

/// What a cell of a vertical table asks of the height of its columns: the
/// height it prefers, whether it states one, and the least its content
/// needs (measured only where a column's height is set).
struct VerticalCellHeights {
    preferred: f32,
    stated: bool,
    minimum: f32,
}

/// The heights `<col>` and `<colgroup>` elements of the table `table_idx`
/// state, one per grid column, or nothing when none states a length.
fn column_heights(doc: &LayoutSession<'_>, table_idx: usize, grid: &TableGrid) -> Vec<Option<f32>> {
    let mut out = Vec::new();
    each_column_run(doc, table_idx, |sizing_node, _, span| {
        let height = resolve_dimension(doc.table_style(sizing_node).size().height, None);
        out.extend(std::iter::repeat_n(height, span));
    });
    let mut out = without_merged(out, &grid.merged_columns);
    if out.iter().all(Option::is_none) {
        out.clear();
    }
    out
}

/// The heights of the columns of a vertical table, which stack along its
/// physical height: each is as high as the tallest cell that starts in it and
/// spans no other column. A cell that spans several columns shares the height
/// it lacks among them, once the narrower spans have settled, and the columns
/// keep the `spacing` between them out of its height. `preferred` holds what
/// each cell of the grid asks for, and `col_heights` the heights the `<col>`
/// elements state, if any. Along with the heights it gives which columns have
/// their height set.
///
/// A column that a `<col>` or one of its own cells sets the height of is as
/// high as the highest of those, or as its cells' content needs where that
/// is more: the other cells' preferences no longer count, as the widths of
/// the cells of a horizontal column that a cell or `<col>` sets the width of
/// do not (CSS 2.1 §17.5.2.2).
fn vertical_column_tracks(
    grid: &TableGrid,
    spacing: f32,
    preferred: &[VerticalCellHeights],
    col_heights: &[Option<f32>],
) -> (Vec<f32>, Vec<bool>) {
    let columns = usize::from(grid.n_cols);
    let mut tracks = vec![0.0f32; columns];
    // A column whose own cell states a height keeps it: a spanning cell asks
    // the other columns for what it lacks first.
    let mut fixed = vec![false; columns];
    let mut stated = vec![0.0f32; columns];
    let mut minimum = vec![0.0f32; columns];
    for (column, height) in col_heights.iter().enumerate().take(columns) {
        if let Some(height) = *height {
            fixed[column] = true;
            stated[column] = height;
        }
    }
    let mut own = vec![false; columns];
    let mut spanning = Vec::new();
    for (cell, heights) in grid.cells.iter().zip(preferred) {
        let start = usize::from(cell.col_start).min(columns);
        let end = start
            .saturating_add(usize::from(cell.col_span))
            .min(columns);
        if end - start > 1 {
            spanning.push((start..end, heights));
        } else if end > start {
            tracks[start] = f32_max_compat(tracks[start], heights.preferred);
            minimum[start] = f32_max_compat(minimum[start], heights.minimum);
            if heights.stated {
                fixed[start] = true;
                stated[start] = f32_max_compat(stated[start], heights.preferred);
            }
            own[start] = true;
        }
    }
    for column in 0..columns {
        if fixed[column] {
            tracks[column] = f32_max_compat(stated[column], minimum[column]);
        }
    }
    if spanning.is_empty() {
        return (tracks, fixed);
    }
    let merged = columns_merged_into_neighbours(&own, spanning.iter().map(|(span, _)| span));
    spanning.sort_by_key(|(span, _)| (span.len(), span.start));
    for (span, heights) in spanning {
        // A cell spanning columns whose heights are all set asks them for its
        // content's minimum alone, unless it sets its own.
        let height = if !heights.stated && span.clone().all(|column| fixed[column]) {
            heights.minimum
        } else {
            heights.preferred
        };
        let current = spanned_size(&tracks[span.clone()], spacing);
        if height > current {
            let members: Vec<usize> = span.filter(|&column| !merged[column]).collect();
            share_column_deficit(&mut tracks, &fixed, &members, height - current);
        }
    }
    (tracks, fixed)
}

/// The columns that take no part in sharing out what a spanning cell lacks
/// because they have no cell of their own and no spanning cell starts or ends
/// beside them: Chromium merges such a column into the column next to it, so
/// the one it joins takes its share. Of a run of such columns with no cell
/// anywhere in it, the first stands for all.
fn columns_merged_into_neighbours<'a>(
    own: &[bool],
    spans: impl Iterator<Item = &'a std::ops::Range<usize>>,
) -> Vec<bool> {
    let columns = own.len();
    // The runs of columns between the places a spanning cell starts or ends.
    let mut cuts = std::collections::BTreeSet::from([0, columns]);
    for span in spans {
        cuts.insert(span.start);
        cuts.insert(span.end);
    }
    let cuts: Vec<usize> = cuts.into_iter().collect();
    let mut merged = vec![false; columns];
    for run in cuts.windows(2) {
        let (start, end) = (run[0], run[1]);
        let anchor = (start..end).find(|&column| own[column]).unwrap_or(start);
        for column in start..end {
            merged[column] = column != anchor && !own[column];
        }
    }
    merged
}

/// Shares the height a spanning cell lacks among the `members` of the columns
/// it spans, as Chromium shares inline size: the columns that state no height
/// (`fixed` is false) take it first, in proportion to their heights, or
/// equally when none has any, and only without such columns do all of them
/// take it in proportion to theirs. The rows of a table share a spanning
/// cell's height by another rule (`share_span_deficit`), as Chromium
/// distributes block size apart from inline size.
fn share_column_deficit(tracks: &mut [f32], fixed: &[bool], members: &[usize], extra: f32) {
    let free: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&column| !fixed[column])
        .collect();
    let takers = if free.is_empty() { members } else { &free };
    let mut heights: Vec<f32> = takers.iter().map(|&column| tracks[column]).collect();
    grow_tracks(&mut heights, extra);
    for (&column, height) in takers.iter().zip(heights) {
        tracks[column] = height;
    }
}

/// Adds `extra` to `tracks` in proportion to their sizes, or equally when none
/// of them has any.
fn grow_tracks(tracks: &mut [f32], extra: f32) {
    let total: f32 = tracks.iter().sum();
    let count = tracks.len() as f32;
    for track in tracks.iter_mut() {
        *track += if total > 0.0 {
            extra * *track / total
        } else {
            extra / count
        };
    }
}

struct VerticalPlacement<'a> {
    /// The tracks of the columns that show, in order.
    inline_tracks: &'a [f32],
    /// Which columns of the grid `visibility: collapse` removes.
    collapsed_columns: &'a [bool],
    rows: RowTrackView<'a>,
    row_origins: &'a [f32],
    origin: Point<f32>,
    spacing: f32,
    reverse: bool,
    /// The columns run from the bottom up.
    columns_backwards: bool,
}

/// Re-map the already measured table grid from horizontal physical axes to
/// vertical writing-mode axes. Vertical cells are re-laid out at their final
/// physical dimensions and aligned on their block axis. Orthogonal horizontal
/// cells retain the normal pass's content layout.
fn reposition_cells_for_vertical_writing(
    doc: &mut LayoutSession<'_>,
    grid: &mut TableGrid,
    placement: VerticalPlacement<'_>,
    cell_candidates: Vec<(usize, OofCandidates)>,
) -> OofCandidates {
    let VerticalPlacement {
        inline_tracks: tracks,
        collapsed_columns,
        rows,
        row_origins,
        origin,
        spacing,
        reverse,
        columns_backwards,
    } = placement;
    let columns_extent = spanned_size(tracks, spacing);
    let mut final_candidates = OofCandidates::new();
    // Zero-height columns still place their cells, as in the measurement pass.
    if !tracks.iter().sum::<f32>().is_finite() {
        for (_, mut candidates) in cell_candidates {
            final_candidates.append(&mut candidates);
        }
        return final_candidates; // cov:ignore: defensive invalid vertical track fallback.
    }
    let mut batches = cell_candidates.into_iter().peekable();
    for cell in &mut grid.cells {
        let mut candidates = if batches
            .peek()
            .is_some_and(|(node, _)| *node == cell.node_id)
        {
            batches.next().unwrap().1
        } else {
            OofCandidates::new()
        };
        // A cell keeps the columns of its span that show, and no height when
        // none does.
        let shown_before = |column: usize| {
            column
                - collapsed_columns[..column.min(collapsed_columns.len())]
                    .iter()
                    .filter(|collapsed| **collapsed)
                    .count()
        };
        let col_start = shown_before(usize::from(cell.col_start)).min(tracks.len());
        let col_end =
            shown_before(usize::from(cell.col_start).saturating_add(usize::from(cell.col_span)))
                .min(tracks.len())
                .max(col_start);
        // A cell whose columns all collapse sits where the column before
        // them ends, without the spacing after it.
        let offset = spanned_size(&tracks[..col_start], spacing)
            + if col_start > 0 && col_end > col_start {
                spacing
            } else {
                0.0
            };
        let height = spanned_size(&tracks[col_start..col_end], spacing);
        let y = origin.y
            + if columns_backwards {
                columns_extent - offset - height
            } else {
                offset
            };
        let cell_width = rows.cell_width(cell);
        let row = usize::from(cell.row);
        let cell_x = if reverse {
            row_origins[row] + rows.widths[row] - cell_width
        } else {
            row_origins[row]
        };
        let Some(layout) = cell.resolved.as_mut() else {
            continue; // cov:ignore: defensive unresolved-cell fallback.
        };
        let old_location = layout.location;
        layout.location = Point { x: cell_x, y };
        layout.size.width = cell_width;
        layout.size.height = height;
        let cell_writing_mode = table_writing_mode(doc, cell.node_id);
        if !cell_writing_mode.is_vertical() {
            // A horizontal cell in a vertical table still aligns content on
            // its own block axis, the physical height, which is now the height
            // of its column and no longer the one the row pass measured. What
            // depends on that height is laid out again, and the room around
            // the content is spread again.
            let mut candidate_offset = Point {
                x: cell_x - old_location.x,
                y: y - old_location.y,
            };
            if let Some(alignment) = cell.alignment {
                let relaid = match alignment.laid_out_definite {
                    Some(definite) if (alignment.height - height).abs() > SAME_EDGE_TOLERANCE => {
                        let (natural, fresh) = relayout_horizontal_cell(
                            doc,
                            cell.node_id,
                            cell.natural_height,
                            cell_width,
                            definite,
                            layout,
                        );
                        candidates = fresh;
                        candidate_offset = Point { x: cell_x, y };
                        Some(natural)
                    }
                    _ => None,
                };
                candidate_offset.y += realign_horizontal_cell(
                    doc,
                    cell.node_id,
                    alignment,
                    cell.baseline_from_flow,
                    relaid,
                    layout,
                );
            }
            candidates.translate(candidate_offset);
            final_candidates.append(&mut candidates);
            doc.store_layout(cell.node_id, layout);
            continue;
        }
        // Re-layout at the final physical dimensions before distributing
        // block-axis free space; the earlier horizontal measurement cannot
        // determine vertical content's occupied block extent.
        let inputs = LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size {
                width: Some(cell_width),
                height: Some(height),
            },
            parent_size: Size {
                width: Some(cell_width),
                height: Some(height),
            },
            available_space: Size {
                width: AvailableSpace::Definite(cell_width),
                height: AvailableSpace::Definite(height),
            },
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let output = super::dispatch::with_final_vertical_table_cell(doc, cell.node_id, |doc| {
            let mut output = layout_cell_contents(doc, cell.node_id, inputs, None);
            let shift = align_vertical_cell_on_block_axis(
                doc,
                cell.node_id,
                cell_writing_mode,
                cell_width,
                layout,
            );
            output.oof_candidates.translate(Point { x: shift, y: 0.0 });
            super::dispatch::finish_vertical_block_oof(
                doc,
                NodeId::from(cell.node_id),
                &inputs,
                output,
            )
        });
        // Replace the earlier batch: the final physical dimensions can change
        // both static-position areas and which descendants the cell claims.
        layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
        candidates = output.oof_candidates;
        candidates.translate(Point { x: cell_x, y });
        final_candidates.append(&mut candidates);
        doc.store_layout(cell.node_id, layout);
    }
    final_candidates
}

/// Lays a horizontal cell out again at the final size in `layout`, the way the
/// row pass did at the height of its row, so that what depends on the height
/// (a child with a percentage height) follows it. Returns the block size of the
/// content to align and the new pending out-of-flow candidates.
fn relayout_horizontal_cell(
    doc: &mut LayoutSession<'_>,
    cell_node: usize,
    natural_height: f32,
    cell_width: f32,
    (table_height_is_definite, cell_height_is_definite): (bool, bool),
    layout: &mut BoxLayout,
) -> (f32, OofCandidates) {
    let height = layout.size.height;
    doc.nodes[cell_node].auto_block_size = None;
    let grew = height > natural_height + SAME_EDGE_TOLERANCE;
    let room = cell_orthogonal_room(doc, cell_node, cell_width, grew.then_some(height));
    let output = layout_cell_contents(
        doc,
        cell_node,
        LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Horizontal,
            known_dimensions: Size {
                width: Some(cell_width),
                height: Some(height),
            },
            parent_size: Size {
                width: Some(cell_width),
                height: table_height_is_definite.then_some(height),
            },
            available_space: Size {
                width: AvailableSpace::Definite(cell_width),
                height: AvailableSpace::Definite(height),
            },
            known_dimensions_are_definite: Size {
                width: true,
                height: cell_height_is_definite,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        },
        room,
    );
    layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
    let aligned_by_its_end = matches!(
        doc.ifc_layout_node(cell_node)
            .expect("table cell layout view")
            .table_vertical_align,
        VerticalAlign::Middle | VerticalAlign::Bottom
    );
    let cell_has_authored_height =
        resolve_dimension(doc.table_style(cell_node).size().height, None).is_some();
    let natural = ((cell_height_is_definite || cell_has_authored_height) && aligned_by_its_end)
        .then(|| horizontal_cell_alignment_height(doc, cell_node, cell_width))
        .flatten()
        .unwrap_or(natural_height);
    (natural, output.oof_candidates)
}

/// Spreads the room a horizontal cell has around its content again, once the
/// cell is `layout.size.height` high instead of the height the row pass aligned
/// it in: the content moves by the change of the shift, and the padding that
/// carries the room follows. `relaid` is the block size of the content when the
/// cell was laid out again, which put its children back where no alignment has
/// moved them. Returns the shift also applied to pending static positions.
fn realign_horizontal_cell(
    doc: &mut LayoutSession<'_>,
    cell_node: usize,
    alignment: BlockAlignment,
    baseline_from_flow: bool,
    relaid: Option<f32>,
    layout: &mut BoxLayout,
) -> f32 {
    let node = doc
        .ifc_layout_node(cell_node)
        .expect("table cell layout view");
    let natural = relaid.unwrap_or(alignment.natural);
    let extra = (layout.size.height - natural).max(0.0);
    let shift = match node.table_vertical_align {
        VerticalAlign::Top => 0.0,
        VerticalAlign::Middle => extra / 2.0,
        VerticalAlign::Bottom => extra,
        // The row's baseline set this shift. It stays where the row put it,
        // but a cell with nothing in flow is not pushed past its own room.
        _ if baseline_from_flow => alignment.shift,
        _ => alignment.shift.min(extra),
    };
    let children = node.children.clone();
    let row_extra = (alignment.height - alignment.natural).max(0.0);
    layout.padding.top += shift - alignment.shift;
    layout.padding.bottom += (extra - shift).max(0.0) - (row_extra - alignment.shift).max(0.0);
    let placed = if relaid.is_some() {
        0.0
    } else {
        alignment.shift
    };
    for child in children {
        if doc.nodes[child].layout_position() != Position::Absolute {
            let mut child_layout = doc.nodes[child].layout;
            child_layout.location.y += shift - placed;
            doc.store_layout(child, &child_layout);
        }
    }
    shift - placed
}

/// Aligns the content of a vertical cell on the block axis of the cell, which
/// is the physical width, once the cell is laid out at its final size: the free
/// room is spread by the vertical alignment of the cell between the block-start
/// and block-end sides, as padding and as a shift of the children.
fn align_vertical_cell_on_block_axis(
    doc: &mut LayoutSession<'_>,
    cell_node: usize,
    cell_writing_mode: WritingMode,
    cell_width: f32,
    layout: &mut BoxLayout,
) -> f32 {
    let node = doc
        .ifc_layout_node(cell_node)
        .expect("table cell layout view");
    let style = doc.table_style(cell_node);
    let mut padding = style.padding().resolve_or_zero(Some(cell_width));
    let border = style.border().resolve_or_zero(Some(cell_width));
    let direction = style.direction();
    let lines = node.ifc.as_ref().and_then(|ifc| ifc.lines.as_ref());
    let has_lines = lines.is_some_and(|lines| !lines.lines.is_empty());
    let rtl = matches!(
        cell_writing_mode,
        WritingMode::VerticalRl | WritingMode::SidewaysRl
    );
    // The left and right edges of the children in flow, with their margins.
    let content_left = padding.left + border.left;
    let (mut left_edge, mut right_edge) = (f32::INFINITY, content_left);
    if !has_lines {
        for &child in &node.children {
            if doc.nodes[child].layout_position() == Position::Absolute {
                continue;
            }
            let child_style = doc.table_style(child);
            // Relative insets move ink after normal flow; they must not
            // consume the cell's alignment space. Taffy leaves floated boxes
            // at their normal positions, so their paint-side offsets are not
            // removed here.
            let offset = if child_style.float() == Float::None {
                let inner_width =
                    cell_width - padding.left - padding.right - border.left - border.right;
                let inset = child_style.inset();
                let left = inset.left.maybe_resolve(Some(inner_width));
                let right = inset.right.maybe_resolve(Some(inner_width));
                // Transposition resolves overconstraints from the block-start
                // side, while the legacy physical pass uses direction.
                let reverse = if doc.nodes[cell_node]
                    .flags
                    .contains(crate::node::NodeFlags::FINAL_VERTICAL_TABLE_CELL)
                {
                    rtl
                } else {
                    direction == Direction::Rtl
                };
                if reverse {
                    right.map(|right| -right).or(left).unwrap_or(0.0)
                } else {
                    left.or(right.map(|right| -right)).unwrap_or(0.0)
                }
            } else {
                0.0
            };
            let child = &doc.ifc_layout_node(child).unwrap().layout;
            left_edge = left_edge.min(child.location.x - offset - child.margin.left);
            right_edge =
                right_edge.max(child.location.x - offset + child.size.width + child.margin.right);
        }
    }
    // The block-start side of a `vertical-rl` cell is on the right. Content
    // the layout placed against it, as the lines of a block with text are,
    // takes only the room between its edges and the right side; content it
    // placed against the left side is taken to reach from there.
    let right_anchored = rtl && !has_lines && left_edge.is_finite() && {
        let content_right = cell_width - padding.right - border.right;
        (content_right - right_edge).abs() < SAME_EDGE_TOLERANCE
    };
    let natural = if has_lines {
        lines.map_or(0.0, |lines| lines.height)
            + padding.left
            + padding.right
            + border.left
            + border.right
    } else if right_anchored {
        right_edge - left_edge + padding.left + padding.right + border.left + border.right
    } else {
        right_edge + padding.right + border.right
    };
    let extra = (cell_width - natural).max(0.0);
    let shift = match node.table_vertical_align {
        VerticalAlign::Middle => extra / 2.0,
        VerticalAlign::Bottom => extra,
        _ => 0.0,
    };
    let child_shift = if rtl {
        if has_lines || right_anchored {
            -shift
        } else {
            extra - shift
        }
    } else {
        shift
    };
    if rtl {
        padding.right += shift;
        padding.left += extra - shift;
    } else {
        padding.left += shift;
        padding.right += extra - shift;
    }
    for child in doc
        .ifc_layout_node(cell_node)
        .expect("table cell layout view")
        .children
        .clone()
    {
        if doc.nodes[child].layout_position() != Position::Absolute {
            let mut child_layout = doc.nodes[child].layout;
            child_layout.location.x += child_shift;
            doc.store_layout(child, &child_layout);
        }
    }
    layout.padding = padding;
    layout.border = border;
    child_shift
}

// ---------------------------------------------------------------------------
// Helpers for style resolution
// ---------------------------------------------------------------------------

fn resolve_dimension(d: Dimension, basis: Option<f32>) -> Option<f32> {
    super::resolve_dimension(d, basis)
}

/// The width the table states: its `width` as a length, or for `stretch` the
/// border-box room the caller offers (CSS Sizing 4 §5.1), which also makes the
/// width a specified one for the fixed layout algorithm. `None` for `auto` and
/// for a `stretch` the caller gives no definite room.
fn stated_table_width(width: Dimension, inputs: &LayoutInput) -> Option<f32> {
    resolve_dimension(width, inputs.parent_size.width).or_else(|| {
        if !matches!(width.expand(), ExpandedDimension::Stretch) {
            return None;
        }
        inputs
            .known_dimensions
            .width
            .or(match inputs.available_space.width {
                AvailableSpace::Definite(room) => Some(room.max(0.0)),
                _ => None,
            })
    })
}

fn resolve_length(lp: LengthPercentage, basis: Option<f32>) -> f32 {
    super::resolve_length_percentage(lp, basis).unwrap_or(0.0)
}

/// Resolve a table's padding or border widths (`rect`) against the width of
/// its containing block (CSS 2.1 §8.4).
fn resolve_table_rect(
    rect: &Edges<LengthPercentage>,
    parent_size: Size<Option<f32>>,
) -> Edges<f32> {
    let w_basis = parent_size.width;
    Edges {
        left: resolve_length(rect.left, w_basis),
        right: resolve_length(rect.right, w_basis),
        top: resolve_length(rect.top, w_basis),
        bottom: resolve_length(rect.bottom, w_basis),
    }
}

// ---------------------------------------------------------------------------
// Fixed layout (CSS 2.1 §17.5.2.1)
// ---------------------------------------------------------------------------

/// The width a first-row cell or a `<col>` gives its column in fixed table
/// layout, against the table width `avail`; `None` leaves the column auto.
fn fixed_column_width(width: Dimension, avail: f32) -> Option<f32> {
    // spec: https://drafts.csswg.org/css-tables-3/#distributing-width-to-columns
    // spec: https://github.com/w3c/csswg-drafts/issues/94
    // A `calc()` that sums a percentage and a length counts as `auto`, even
    // in fixed table layout. The style layer folds a `calc()` with only a
    // percentage or only a length into that percentage or length, so every
    // `calc()` left here is such a sum.
    if width.is_calc() {
        return None;
    }
    resolve_dimension(width, Some(avail))
}

/// A percentage share and its content-box border and padding contribution.
#[derive(Clone, Copy, Debug)]
struct FixedPercent {
    share: f32,
    edges: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct FixedColumn {
    width: Option<f32>,
    percent: Option<FixedPercent>,
    floor: f32,
    ceiling: Option<f32>,
}

impl FixedColumn {
    fn constrain(self, width: f32) -> f32 {
        self.ceiling
            .map_or(width, |ceiling| width.min(ceiling))
            .max(self.floor)
    }

    fn minimum(self) -> f32 {
        if self.percent.is_some() {
            self.floor
        } else {
            self.width.unwrap_or(self.floor)
        }
    }
}

fn fixed_percent(width: Dimension, edges: f32) -> Option<FixedPercent> {
    match width.expand() {
        ExpandedDimension::Percent(share) => Some(FixedPercent { share, edges }),
        _ => None,
    }
}

/// Preferred widths and their origins, before distributing the table's room.
fn fixed_column_constraints(grid: &TableGrid, avail: f32) -> Vec<FixedColumn> {
    let n = usize::from(grid.n_cols);
    let mut columns = vec![FixedColumn::default(); n];
    // A column's length takes precedence over the first row's cells.
    // A percentage column keeps the larger column or first-row percentage.
    for (column, sizing) in columns.iter_mut().zip(&grid.col_widths) {
        if let Some(width) = fixed_column_width(sizing.width, avail) {
            let minimum = resolve_dimension(sizing.min_width, None);
            let maximum = resolve_dimension(sizing.max_width, None);
            column.floor = minimum.unwrap_or(0.0);
            column.ceiling =
                maximum.filter(|&maximum| !minimum.is_some_and(|minimum| minimum > maximum));
            column.width = Some(column.constrain(width));
            column.percent = fixed_percent(sizing.width, 0.0);
        }
    }
    for cell in &grid.cells {
        if cell.row != 0 || cell.col_span != 1 {
            continue;
        }
        if let Some(column) = columns.get_mut(usize::from(cell.col_start)) {
            let percent = fixed_percent(cell.specified_width, cell.percent_border_padding);
            let larger_percent = column
                .percent
                .zip(percent)
                .is_some_and(|(column, cell)| cell.share > column.share);
            if (column.width.is_none() || larger_percent)
                && let Some(width) = fixed_column_width(cell.specified_width, avail)
            {
                column.percent = percent;
                column.width = Some(width + percent.map_or(0.0, |percent| percent.edges));
            }
        }
    }
    // A column minimum supplies a preferred width only if neither a column
    // width nor a first-row cell has already supplied one.
    for (column, sizing) in columns.iter_mut().zip(&grid.col_widths) {
        if column.width.is_none()
            && let Some(minimum) = resolve_dimension(sizing.min_width, None)
        {
            column.floor = minimum;
            column.ceiling =
                resolve_dimension(sizing.max_width, None).filter(|&maximum| minimum <= maximum);
            column.width = Some(column.constrain(minimum));
        }
    }
    for cell in &grid.cells {
        if cell.row == 0
            && cell.col_span == 1
            && let Some(column) = columns.get_mut(usize::from(cell.col_start))
        {
            column.floor = column
                .floor
                .max(resolve_dimension(cell.specified_min_width, Some(avail)).unwrap_or(0.0));
            column.width = column.width.map(|width| width.max(column.floor));
        }
    }
    for cell in &grid.cells {
        if cell.row != 0 || cell.col_span <= 1 {
            continue;
        }
        let Some(width) = fixed_column_width(cell.specified_width, avail) else {
            continue;
        };
        let range =
            cell_column_range(cell, n).expect("validated table cell spans existing columns");
        let count = range.len() as f32;
        for column in &mut columns[range] {
            if column.width.is_none() {
                column.width = Some((width / count).max(column.floor));
                column.percent =
                    fixed_percent(cell.specified_width, 0.0).map(|percent| FixedPercent {
                        share: percent.share / count,
                        edges: 0.0,
                    });
            }
        }
    }
    columns
}

fn fixed_percent_scale(columns: &[FixedColumn]) -> f32 {
    let sum: f32 = columns
        .iter()
        .filter_map(|column| column.percent)
        .map(|percent| percent.share)
        .sum();
    if sum > 1.0 { 1.0 / sum } else { 1.0 }
}

/// Intrinsic sizes of a fixed table use declared lengths for constrained
/// columns. Only auto and percentage columns need max-content measurement.
fn fixed_intrinsic_width(
    doc: &mut LayoutSession<'_>,
    grid: &TableGrid,
    spacing: f32,
    insets: f32,
    maximum: bool,
) -> f32 {
    let mut grid = grid.clone();
    normalize_fixed_cells(doc, &mut grid, 0.0, spacing);
    let columns = fixed_column_constraints(&grid, 0.0);
    let minimum: f32 = columns.iter().map(|column| column.minimum()).sum();
    if !maximum {
        return minimum + insets;
    }
    let mut max_widths: Vec<_> = columns.iter().map(|column| column.minimum()).collect();
    let mut known: Vec<_> = columns
        .iter()
        .map(|column| column.width.is_some() && column.percent.is_none())
        .collect();
    for cell in grid.cells.iter().filter(|cell| cell.row == 0) {
        let range = cell_column_range(cell, columns.len()).expect("validated fixed intrinsic grid");
        if range.clone().all(|column| known[column]) {
            continue;
        }
        let contribution = if let ExpandedDimension::Length(width) = cell.specified_width.expand() {
            let style = doc.table_style(cell.node_id);
            let padding = style.padding().resolve_or_zero(Some(0.0));
            let border = style.border().resolve_or_zero(Some(0.0));
            let edges = padding.left + padding.right + border.left + border.right;
            let maximum = resolve_dimension(style.max_size().width.into(), None).map(|maximum| {
                let outer = if style.box_sizing() == BoxSizing::ContentBox {
                    maximum + edges
                } else {
                    maximum.max(edges)
                };
                (outer - spacing * f32::from(cell.col_span.saturating_sub(1))).max(0.0)
            });
            maximum.map_or(width, |maximum| width.min(maximum))
        } else {
            let outer = measure_cell_inline(
                doc,
                cell.node_id,
                AvailableSpace::MAX_CONTENT,
                SizingMode::ContentSize,
            );
            (outer - spacing * f32::from(cell.col_span.saturating_sub(1))).max(0.0)
        } / f32::from(cell.col_span);
        for column in range {
            if !known[column] {
                max_widths[column] = max_widths[column].max(contribution);
                known[column] = true;
            }
        }
    }
    let scale = fixed_percent_scale(&columns);
    let shares: Vec<_> = columns
        .iter()
        .map(|column| column.percent.map_or(0.0, |percent| percent.share * scale))
        .collect();
    let percent_max: Vec<_> = columns
        .iter()
        .zip(&max_widths)
        .map(|(column, &width)| {
            (width - column.percent.map_or(0.0, |percent| percent.edges)).max(0.0)
        })
        .collect();
    let maximum = percent_columns_max_content_width(max_widths.iter().sum(), &percent_max, &shares);
    // A full percentage allocation leaves no finite intrinsic width for
    // length columns. Match Chromium's finite table intrinsic fallback so
    // later percentage distribution cannot produce infinity minus infinity.
    let maximum = if maximum.is_infinite() {
        UNBOUNDED_PERCENT_TABLE_WIDTH
    } else {
        maximum
    };
    maximum.max(minimum) + insets
}

/// Distribute the fixed table's room before removing collapsed columns.
/// Lengths share excess space after percentages; auto columns take the
/// remainder. Percentages shrink if the assigned lengths leave less room.
fn resolve_fixed_column_widths(grid: &TableGrid, avail: f32, overlap: f32) -> Vec<f32> {
    // Internal border overlap compensates for the full-border cell model;
    // it is not extra space to distribute among explicitly sized columns.
    let surplus_target = (avail - overlap).max(0.0);
    let minimum: f32 = fixed_column_constraints(grid, 0.0)
        .iter()
        .map(|column| column.minimum())
        .sum();
    let avail = avail.max(minimum);
    let columns = fixed_column_constraints(grid, avail);
    let n = columns.len();
    let scale = fixed_percent_scale(&columns);
    let mut fixed: Vec<_> = columns
        .iter()
        .map(|column| {
            if let Some(percent) = column.percent {
                Some(column.constrain(percent.share * scale * avail + percent.edges))
            } else {
                column.width
            }
        })
        .collect();
    let mut floors: Vec<_> = columns.iter().map(|column| column.floor).collect();
    let automatic_count = columns
        .iter()
        .filter(|column| column.width.is_none())
        .count();
    let length_sum: f32 = columns
        .iter()
        .zip(&fixed)
        .filter(|(column, _)| column.percent.is_none())
        .filter_map(|(_, width)| *width)
        .sum();
    let percent_sum: f32 = columns
        .iter()
        .zip(&fixed)
        .filter(|(column, _)| column.percent.is_some())
        .filter_map(|(_, width)| *width)
        .sum();
    if automatic_count == 0 && length_sum > 0.0 {
        let extra = (surplus_target - percent_sum - length_sum).max(0.0);
        for (column, width) in columns.iter().zip(&mut fixed) {
            if column.percent.is_none()
                && let Some(width) = width
            {
                *width += extra * *width / length_sum;
            }
        }
    }
    let assigned_lengths: f32 = columns
        .iter()
        .zip(&fixed)
        .filter(|(column, _)| column.percent.is_none())
        .filter_map(|(_, width)| *width)
        .sum();
    let percent_room = (avail - assigned_lengths).max(0.0);
    if percent_sum > percent_room {
        for (column, width) in columns.iter().zip(&mut fixed) {
            if column.percent.is_some()
                && let Some(width) = width
            {
                *width = (*width * percent_room / percent_sum).max(column.floor);
            }
        }
    }
    let fixed_sum: f32 = fixed.iter().flatten().sum();
    let mut remaining = (avail - fixed_sum).max(0.0);
    let reclaimable: Vec<_> = fixed.iter().map(Option::is_none).collect();
    let mut automatic: Vec<_> = (0..n).filter(|&c| reclaimable[c]).collect();
    // A minimum does not make an auto column fixed. Allocate the largest
    // floors first, then divide the remaining space among the other columns.
    automatic.sort_by(|&a, &b| floors[b].total_cmp(&floors[a]));
    let mut count = automatic.len();
    for &column in &automatic {
        let share = (remaining / count as f32).max(0.0);
        let width = floors[column].max(share);
        fixed[column] = Some(width);
        remaining = (remaining - width).max(0.0);
        count -= 1;
    }
    let mut widths: Vec<_> = fixed
        .into_iter()
        .map(|width| width.unwrap_or(0.0))
        .collect();
    // With no positive length or auto columns, percentages share the excess.
    if automatic.is_empty() && length_sum == 0.0 {
        let has_percent = columns.iter().any(|column| column.percent.is_some());
        let selected: Vec<_> = columns
            .iter()
            .enumerate()
            .filter(|(_, column)| !has_percent || column.percent.is_some())
            .map(|(index, _)| index)
            .collect();
        let total: f32 = selected.iter().map(|&index| widths[index]).sum();
        let extra = (surplus_target - widths.iter().sum::<f32>()).max(0.0);
        for &index in &selected {
            widths[index] += if total > 0.0 {
                extra * widths[index] / total
            } else {
                extra / selected.len() as f32
            };
        }
    }
    // The first row's spanning cells, as their columns and minimum width.
    let first_row_spans: Vec<(usize, usize, f32)> = grid
        .cells
        .iter()
        .filter(|cell| cell.row == 0 && cell.col_span > 1)
        .filter_map(|cell| {
            let start = usize::from(cell.col_start);
            let end = (start + usize::from(cell.col_span)).min(n);
            let minimum = resolve_dimension(cell.specified_min_width, Some(avail)).unwrap_or(0.0);
            (start < end).then_some((start, end, minimum))
        })
        .collect();
    // First-row spans are disjoint. Reserve each other span's minimum
    // proportionally in its auto columns before any span draws from them.
    for &(start, end, minimum) in &first_row_spans {
        let fixed_sum: f32 = (start..end)
            .filter(|&c| !reclaimable[c])
            .map(|c| widths[c])
            .sum();
        let floor_sum: f32 = (start..end)
            .filter(|&c| reclaimable[c])
            .map(|c| floors[c])
            .sum();
        let spare: f32 = (start..end)
            .filter(|&c| reclaimable[c])
            .map(|c| (widths[c] - floors[c]).max(0.0))
            .sum();
        let reserve = (minimum - fixed_sum - floor_sum).max(0.0).min(spare);
        if spare > 0.0 {
            for c in start..end {
                if reclaimable[c] {
                    floors[c] += reserve * (widths[c] - floors[c]).max(0.0) / spare;
                }
            }
        }
    }
    for &(start, end, minimum) in &first_row_spans {
        let current: f32 = widths[start..end].iter().sum();
        if minimum > current {
            let deficit = minimum - current;
            let donor_space: f32 = (0..n)
                .filter(|&c| (c < start || c >= end) && reclaimable[c])
                .map(|c| (widths[c] - floors[c]).max(0.0))
                .sum();
            let reclaimed = deficit.min(donor_space);
            if donor_space > 0.0 {
                for c in 0..n {
                    if (c < start || c >= end) && reclaimable[c] {
                        widths[c] -= reclaimed * (widths[c] - floors[c]).max(0.0) / donor_space;
                    }
                }
            }
            for c in start..end {
                widths[c] += deficit / (end - start) as f32;
                // Subsequent spans must not undo this satisfied minimum.
                floors[c] = floors[c].max(widths[c]);
            }
        }
    }
    widths
}

// ---------------------------------------------------------------------------
// Collapsed borders (CSS 2.1 §17.6.2, simplified max-width resolution)
// ---------------------------------------------------------------------------

/// Collapsed-line metrics for one table.
///
/// - `col_overlaps[i]` — width absorbed between column `i` and `i + 1`
///   (length `n_cols - 1`; empty for ≤1 column).
/// - `row_overlaps[j]` — same between row `j` and `j + 1`; zero for prepared
///   horizontal tables, whose block tracks meet without overlap.
/// - `outer_*` — the space the table keeps outside the cells on each side:
///   the width its own border has beyond the narrowest border of the edge
///   cells, which the box of each of those cells already contains.
///   Prepared horizontal tables replace top/bottom with the outer halves of
///   the resolved lines before visibility collapse.
///
/// Separate model: all overlaps zero and outers equal the table's own
/// border widths ([`CollapsedLines::separate`]).
#[derive(Debug)]
struct CollapsedLines {
    col_overlaps: Vec<f32>,
    row_overlaps: Vec<f32>,
    outer_left: f32,
    outer_right: f32,
    outer_top: f32,
    outer_bottom: f32,
}

impl CollapsedLines {
    /// The inline-axis width the collapsed borders take from the table: the
    /// outer left and right borders, less the overlaps between columns.
    fn inline_border_width(&self) -> f32 {
        self.outer_left + self.outer_right - self.col_overlaps.iter().sum::<f32>()
    }

    /// Turn the narrowest border of the cells along each edge, which `outer_*`
    /// holds (infinite where no cell reaches the edge), into the width the
    /// table's own border reaches beyond it. The border of an edge cell is
    /// part of the box of the cell, so the table keeps outside the cells only
    /// what its own border has beyond theirs; counting both would take the
    /// border of the cells twice. A cell the table's border wins over has none
    /// of its own, and the narrowest border is what keeps its content from
    /// reaching under the table's.
    fn extend_beyond_edge_cells(&mut self, table_border: &Edges<f32>) {
        let beyond = |table: f32, cells: f32| {
            let cells = if cells.is_finite() { cells } else { 0.0 };
            (table - cells).max(0.0)
        };
        self.outer_left = beyond(table_border.left, self.outer_left);
        self.outer_right = beyond(table_border.right, self.outer_right);
        self.outer_top = beyond(table_border.top, self.outer_top);
        self.outer_bottom = beyond(table_border.bottom, self.outer_bottom);
    }

    fn separate(table_border: &Edges<f32>) -> Self {
        Self {
            col_overlaps: Vec::new(),
            row_overlaps: Vec::new(),
            outer_left: table_border.left,
            outer_right: table_border.right,
            outer_top: table_border.top,
            outer_bottom: table_border.bottom,
        }
    }
}

/// The cell covering grid position (`row`, `col`), following spans.
fn cell_at<'a>(
    grid: &'a TableGrid,
    index: &CellIndex,
    row: u16,
    col: u16,
) -> Option<(usize, &'a CellPlacement)> {
    index.at(row, col).map(|cell| (cell, &grid.cells[cell]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellBorderSide {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy)]
struct CollapsedBorderCandidate {
    border: ComputedBorder,
    taffy_width: LengthPercentage,
    /// The kind and the order in the table of the box the border comes
    /// from, which decides between equal lines where they meet.
    origin: u32,
}

fn border_candidate(
    doc: &LayoutSession<'_>,
    node_id: usize,
    side: CellBorderSide,
) -> Option<CollapsedBorderCandidate> {
    // An earlier resolution step may already have replaced a side.
    let node = &doc.ifc_layout_node(node_id).expect("table box layout view");
    let borders = node
        .collapsed_border
        .as_ref()
        .or(node.computed_border.as_ref())?;
    let border = match side {
        CellBorderSide::Top => borders.top,
        CellBorderSide::Right => borders.right,
        CellBorderSide::Bottom => borders.bottom,
        CellBorderSide::Left => borders.left,
    };
    // The width the box declares: a collapsed table's own layout border is
    // the used outer half of its lines, which the resolution here yields.
    let taffy_width = LengthPercentage::length(border.width().px());
    // Columns and column groups come in document order.
    let order = u32::try_from(node_id)
        .unwrap_or(u32::MAX)
        .min(border_state::ORIGIN_ORDER_MASK);
    let origin = match node.display() {
        DisplayValue::TableColumn => border_state::COLUMN_ORIGIN | order,
        DisplayValue::TableColumnGroup => border_state::COLUMN_GROUP_ORIGIN | order,
        _ => border_state::TABLE_ORIGIN,
    };
    Some(CollapsedBorderCandidate {
        border,
        taffy_width,
        origin,
    })
}

fn border_style_rank(style: BorderStyle) -> u8 {
    match style {
        BorderStyle::Double => 8,
        BorderStyle::Solid => 7,
        BorderStyle::Dashed => 6,
        BorderStyle::Dotted => 5,
        BorderStyle::Ridge => 4,
        BorderStyle::Outset => 3,
        BorderStyle::Groove => 2,
        BorderStyle::Inset => 1,
        BorderStyle::None => 0,
        BorderStyle::Hidden => 9,
        _ => 0, // cov:ignore: BorderStyle is non-exhaustive and has no other current variants.
    }
}

fn collapsed_border_winner(
    leading: CollapsedBorderCandidate,
    trailing: CollapsedBorderCandidate,
) -> CollapsedBorderCandidate {
    let leading_style = leading.border.style();
    let trailing_style = trailing.border.style();
    if leading_style == BorderStyle::Hidden {
        return leading;
    }
    if trailing_style == BorderStyle::Hidden {
        return trailing;
    }
    if leading_style == BorderStyle::None {
        return trailing;
    }
    if trailing_style == BorderStyle::None {
        return leading;
    }

    let width_order = leading
        .border
        .width()
        .px()
        .total_cmp(&trailing.border.width().px());
    if width_order.is_gt() {
        return leading;
    }
    if width_order.is_lt() {
        return trailing;
    }

    if border_style_rank(leading_style) >= border_style_rank(trailing_style) {
        leading
    } else {
        trailing
    }
}

/// The side of `sides` facing `side`.
fn border_side(sides: &mut Sides<ComputedBorder>, side: CellBorderSide) -> &mut ComputedBorder {
    match side {
        CellBorderSide::Top => &mut sides.top,
        CellBorderSide::Right => &mut sides.right,
        CellBorderSide::Bottom => &mut sides.bottom,
        CellBorderSide::Left => &mut sides.left,
    }
}

/// Resolve every shared border between adjacent cells. Each segment's winner
/// is decided from the cells' borders before any segment is resolved, so a
/// cell spanning several neighbours does not carry one segment's winner into
/// the next. A spanning cell paints the strongest winner along its side;
/// each neighbour paints its own segment's winner.
fn resolve_collapsed_cell_borders(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    index: &CellIndex,
) {
    const SIDES: [CellBorderSide; 4] = [
        CellBorderSide::Top,
        CellBorderSide::Right,
        CellBorderSide::Bottom,
        CellBorderSide::Left,
    ];
    // Keep the original candidates in the order used by the cell index.
    let before: Vec<_> = grid
        .cells
        .iter()
        .map(|cell| SIDES.map(|side| state.candidate(doc, cell.node_id, side)))
        .collect();
    let resolve = |state: &mut BorderState,
                   leading: usize,
                   leading_side: CellBorderSide,
                   trailing: usize,
                   trailing_side: CellBorderSide| {
        let (Some(first), Some(second)) = (
            before[leading][leading_side as usize],
            before[trailing][trailing_side as usize],
        ) else {
            return;
        };
        let winner = collapsed_border_winner(first, second);
        keep_stronger_side(
            doc,
            state,
            grid.cells[leading].node_id,
            leading_side,
            winner,
        );
        keep_stronger_side(
            doc,
            state,
            grid.cells[trailing].node_id,
            trailing_side,
            winner,
        );
    };

    if let Some(segments) = index.boundary_segments(grid) {
        for segment in &segments.vertical {
            if segment.boundary == 0 || segment.boundary == usize::from(grid.n_cols) {
                continue;
            }
            let left = &grid.cells[segment.leading];
            let right = &grid.cells[segment.trailing];
            if usize::from(left.col_start + left.col_span) == segment.boundary
                && usize::from(right.col_start) == segment.boundary
            {
                resolve(
                    state,
                    segment.leading,
                    CellBorderSide::Right,
                    segment.trailing,
                    CellBorderSide::Left,
                );
            }
        }
        for segment in &segments.horizontal {
            let above = &grid.cells[segment.leading];
            let below = &grid.cells[segment.trailing];
            if usize::from(above.row.saturating_add(above.row_span)) == segment.boundary
                && usize::from(below.row) == segment.boundary
            {
                resolve(
                    state,
                    segment.leading,
                    CellBorderSide::Bottom,
                    segment.trailing,
                    CellBorderSide::Top,
                );
            }
        }
        return;
    }

    let column_count = grid.n_cols as usize;
    for boundary in 1..column_count {
        for row in 0..grid.rows.len() {
            let row = row as u16;
            let left = cell_at(grid, index, row, (boundary - 1) as u16)
                .filter(|(_, cell)| cell.col_start + cell.col_span == boundary as u16);
            let right = cell_at(grid, index, row, boundary as u16)
                .filter(|(_, cell)| cell.col_start == boundary as u16);
            if let (Some((left, _)), Some((right, _))) = (left, right) {
                resolve(
                    state,
                    left,
                    CellBorderSide::Right,
                    right,
                    CellBorderSide::Left,
                );
            }
        }
    }

    for boundary in 1..grid.rows.len() {
        for column in 0..column_count {
            let boundary = boundary as u16;
            let column = column as u16;
            let above = cell_at(grid, index, boundary - 1, column)
                .filter(|(_, cell)| cell.row.saturating_add(cell.row_span) == boundary);
            let below =
                cell_at(grid, index, boundary, column).filter(|(_, cell)| cell.row == boundary);
            if let (Some((above, _)), Some((below, _))) = (above, below) {
                resolve(
                    state,
                    above,
                    CellBorderSide::Bottom,
                    below,
                    CellBorderSide::Top,
                );
            }
        }
    }
}

/// Give `node_id`'s `side` the stronger of the border it already paints and
/// `winner`.
fn keep_stronger_side(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    node_id: usize,
    side: CellBorderSide,
    winner: CollapsedBorderCandidate,
) {
    // The pair winner is passed first so it wins ties: a cell's own border
    // must not beat the winner of its segment by equality alone.
    let stronger = match state.candidate(doc, node_id, side) {
        Some(current) => collapsed_border_winner(winner, current),
        None => winner, // cov:ignore: the pair's own candidate came from this side.
    };
    state.take_side(node_id, side, stronger);
}

/// Resolve each cell's sides against the borders of the rows they lie on
/// (CSS 2.1 §17.6.2.1): its top against its first row, its bottom against
/// its last row, and an edge cell's left and right against its row. A cell
/// wins ties over a row. Rows then paint nothing themselves; their borders
/// live on in the cells that took them.
fn resolve_collapsed_row_borders(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
) {
    let last_col = grid.n_cols;
    for index in 0..grid.cells.len() {
        let cell = &grid.cells[index];
        // An anonymous row is recorded by its first cell, which has no row
        // border of its own to contribute.
        let row_box = |index: usize| {
            grid.rows.get(index).copied().filter(|&row| {
                doc.ifc_layout_node(row)
                    .is_some_and(|node| node.display() == DisplayValue::TableRow)
            })
        };
        let first_row = row_box(usize::from(cell.row));
        let last_row =
            row_box(usize::from(cell.row.saturating_add(cell.row_span)).saturating_sub(1));
        let node_id = cell.node_id;
        let sides = [
            (first_row, CellBorderSide::Top),
            (last_row, CellBorderSide::Bottom),
            (
                first_row.filter(|_| cell.col_start == 0),
                CellBorderSide::Left,
            ),
            (
                first_row.filter(|_| cell.col_start + cell.col_span == last_col),
                CellBorderSide::Right,
            ),
        ];
        for (row, side) in sides {
            let Some(row) = row else {
                continue;
            };
            let (Some(own), Some(row_border)) = (
                state.candidate(doc, node_id, side),
                state.candidate(doc, row, side),
            ) else {
                continue;
            };
            let winner = collapsed_border_winner(own, row_border);
            state.take_side(node_id, side, winner);
        }
    }
    for &row in &grid.rows {
        if doc
            .ifc_layout_node(row)
            .is_none_or(|node| node.display() != DisplayValue::TableRow)
        {
            continue;
        }
        state.suppress_row(doc, row);
    }
}

/// The row group box around a grid row, looking through `display: contents`
/// wrappers as `row_groups` does. An anonymous row is recorded by its first
/// cell, whose parent is then the group.
fn row_group_of(doc: &Document, row: usize) -> Option<usize> {
    doc.ancestors(row)
        .find(|&id| doc.nodes[id].display() != DisplayValue::Contents)
        .filter(|&id| {
            matches!(
                doc.nodes[id].display(),
                DisplayValue::TableRowGroup
                    | DisplayValue::TableHeaderGroup
                    | DisplayValue::TableFooterGroup
            )
        })
}

/// The `<col>` and `<colgroup>` boxes over each column of `grid`, in grid
/// order, as far as the table has columns of either. A `<colgroup>` without
/// `<col>` children is only a group. With `columns_removed`, `grid` is the
/// one without its collapsed columns, and so are the parts.
fn column_parts(
    doc: &Document,
    table_idx: usize,
    grid: &TableGrid,
    columns_removed: bool,
) -> Vec<(Option<usize>, Option<usize>)> {
    let mut out = Vec::new();
    each_column_run(doc, table_idx, |node, collapsed, span| {
        let part = if doc.nodes[node].display() == DisplayValue::TableColumnGroup {
            (None, Some(node))
        } else {
            let group = doc
                .ancestors(node)
                .find(|&id| doc.nodes[id].display() != DisplayValue::Contents)
                .filter(|&id| doc.nodes[id].display() == DisplayValue::TableColumnGroup);
            (Some(node), group)
        };
        out.extend(std::iter::repeat_n((part, collapsed), span));
    });
    without_merged(out, &grid.merged_columns)
        .into_iter()
        .filter(|&(_, collapsed)| !(collapsed && columns_removed))
        .map(|(part, _)| part)
        .collect()
}

/// Resolve the sides of each cell that lie on the edges of its row group,
/// column and column group against the borders of those boxes (CSS 2.1
/// §17.6.2.1). This runs after the cells have resolved against each other, so
/// each side already holds the winner among the cells and rows on its line,
/// which wins a tie with any of these boxes; of the boxes, a row group wins
/// over a column and a column over a column group. The row groups then paint
/// nothing of their own, as rows do not.
///
/// The parts reach only the cells along their edges: where a slot on a group's
/// outer edge holds no cell, that part of the group's border is not drawn.
/// The columns are left out when `columns` has more of them than `grid`.
fn resolve_collapsed_part_borders(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    columns: &[(Option<usize>, Option<usize>)],
) {
    use CellBorderSide::{Bottom, Left, Right, Top};
    let groups: Vec<Option<usize>> = grid
        .rows
        .iter()
        .map(|&row| row_group_of(doc, row))
        .collect();
    let rows = groups.len();
    let cols = usize::from(grid.n_cols);
    let columns = if columns.len() <= cols { columns } else { &[] };
    let group = |row: usize| groups.get(row).copied().flatten();
    let column = |col: usize| columns.get(col).and_then(|part| part.0);
    let column_group = |col: usize| columns.get(col).and_then(|part| part.1);
    let candidate =
        |part: Option<usize>, side| part.and_then(|part| state.part_candidate(doc, part, side));
    // The border on the line before track `index`, where two boxes of
    // `parts` meet or one ends: the box before the line wins a tie, as the
    // upper or left of two boxes of a kind does. `far` and `near` are the
    // sides of the boxes before and after the line that lie on it. A group
    // has no line inside it, but a `<col>` spanning several columns makes a
    // box for each of them, so with `per_track` every line counts.
    let line =
        |parts: &dyn Fn(usize) -> Option<usize>, index: usize, (far, near), per_track: bool| {
            let before = index.checked_sub(1).and_then(parts);
            let after = parts(index);
            if before == after && !per_track {
                return None;
            }
            candidate(before, far)
                .into_iter()
                .chain(candidate(after, near))
                .reduce(collapsed_border_winner)
        };
    // The `side` borders of the boxes of `parts` over `tracks`, when the cell
    // lies on that edge of the table: a cell spanning several columns takes
    // the strongest of their borders.
    let edge = |parts: &dyn Fn(usize) -> Option<usize>,
                tracks: std::ops::RangeInclusive<usize>,
                side,
                on_edge: bool| {
        if !on_edge {
            return None;
        }
        tracks
            .filter_map(|track| candidate(parts(track), side))
            .reduce(collapsed_border_winner)
    };
    let mut resolved = Vec::with_capacity(grid.cells.len());
    for cell in &grid.cells {
        let first_row = usize::from(cell.row);
        let last_row = (first_row + usize::from(cell.row_span))
            .min(rows)
            .saturating_sub(1);
        let first_col = usize::from(cell.col_start);
        let last_col = (first_col + usize::from(cell.col_span))
            .min(cols)
            .saturating_sub(1);
        // A row spans no row group boundary, so the cell's first row names
        // its group.
        let left_right = first_row..=first_row;
        let span = first_col..=last_col;
        // In the order the boxes take part: row group, column, column group.
        let sides = [
            (Top, line(&group, first_row, (Bottom, Top), false)),
            (Bottom, line(&group, last_row + 1, (Bottom, Top), false)),
            (Left, edge(&group, left_right.clone(), Left, first_col == 0)),
            (Right, edge(&group, left_right, Right, last_col + 1 == cols)),
            (Left, line(&column, first_col, (Right, Left), true)),
            (Right, line(&column, last_col + 1, (Right, Left), true)),
            (Top, edge(&column, span.clone(), Top, first_row == 0)),
            (
                Bottom,
                edge(&column, span.clone(), Bottom, last_row + 1 == rows),
            ),
            (Left, line(&column_group, first_col, (Right, Left), false)),
            (
                Right,
                line(&column_group, last_col + 1, (Right, Left), false),
            ),
            (Top, edge(&column_group, span.clone(), Top, first_row == 0)),
            (
                Bottom,
                edge(&column_group, span, Bottom, last_row + 1 == rows),
            ),
        ];
        resolved.push((cell.node_id, sides));
    }
    for (node_id, sides) in resolved {
        for (side, border) in sides {
            if let Some(border) = border
                && let Some(own) = state.candidate(doc, node_id, side)
            {
                state.take_side(node_id, side, collapsed_border_winner(own, border));
            }
        }
    }
    for group in groups.into_iter().flatten() {
        state.suppress_row(doc, group);
    }
}

/// Resolve each edge cell's outer side against the table's own border on
/// that side (CSS 2.1 §17.6.2.1). A cell wins ties over the table. When the
/// table's border wins, the table paints that edge, so the cell's side takes
/// no width and paints nothing.
fn resolve_collapsed_table_edges(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    table_idx: usize,
) {
    let last_row = grid.rows.len() as u16;
    let last_col = grid.n_cols;
    for cell in &grid.cells {
        let (node_id, sides) = (
            cell.node_id,
            [
                (cell.row == 0, CellBorderSide::Top),
                (
                    cell.row.saturating_add(cell.row_span) >= last_row,
                    CellBorderSide::Bottom,
                ),
                (cell.col_start == 0, CellBorderSide::Left),
                (
                    cell.col_start + cell.col_span == last_col,
                    CellBorderSide::Right,
                ),
            ],
        );
        for (on_edge, side) in sides {
            if !on_edge {
                continue;
            }
            let (Some(own), Some(table)) = (
                state.candidate(doc, node_id, side),
                state.candidate(doc, table_idx, side),
            ) else {
                continue;
            };
            let winner = collapsed_border_winner(own, table);
            if winner.border == own.border && winner.taffy_width == own.taffy_width {
                continue;
            }
            // The table paints its own line along the whole edge; the cell
            // takes it too, without a width or paint of its own, so that the
            // junctions on the edge weigh the table's line against the lines
            // that meet it there.
            state.take_table_side(
                node_id,
                side,
                CollapsedBorderCandidate {
                    taffy_width: LengthPercentage::length(0.0),
                    ..winner
                },
            );
        }
    }
}

/// Decide which side paints each corner of every cell of `grid`, once the
/// borders are resolved. Where border lines meet, the strongest of them takes
/// the whole junction rather than each cell cutting its corner along the
/// diagonal: the widest line, then the one with the stronger style (CSS 2.1
/// §17.6.2.1), then the one whose border comes from the more specific kind
/// of box, and then from the box earlier in the table, as Chromium paints
/// it. Between lines of the same box, the line after the junction comes
/// before the one before it, and a horizontal line before a vertical one.
fn resolve_collapsed_corners(state: &mut BorderState, grid: &TableGrid) {
    use crate::paint_rules::{CollapsedCorners, CornerOwner};
    use CellBorderSide::{Bottom, Left, Right, Top};
    let (n_rows, n_cols) = (grid.rows.len(), usize::from(grid.n_cols));
    // The edges of the cells, each as (grid line, first track, end track,
    // cell slot), in grid line order: the work follows the number of cells
    // rather than the area of the grid, and a side that faces an empty slot
    // of the grid still meets its junctions.
    let mut edges: [Vec<(usize, usize, usize, usize)>; 4] = Default::default();
    for (slot, cell) in grid.cells.iter().enumerate() {
        let (row, col) = (usize::from(cell.row), usize::from(cell.col_start));
        let row_end = (row + usize::from(cell.row_span)).min(n_rows);
        let col_end = (col + usize::from(cell.col_span)).min(n_cols);
        // An empty range covers no track, so it never meets a junction.
        let [tops, bottoms, lefts, rights] = &mut edges;
        tops.push((row, col, col_end, slot));
        bottoms.push((row_end, col, col_end, slot));
        lefts.push((col, row, row_end, slot));
        rights.push((col_end, row, row_end, slot));
    }
    for list in &mut edges {
        list.sort_unstable();
    }
    let [tops, bottoms, lefts, rights] = &edges;
    // The cell in `list` whose edge on grid line `line` covers track
    // `track`.
    let edge_at = |list: &[(usize, usize, usize, usize)], line: usize, track: usize| {
        let after = list.partition_point(|&(at, start, _, _)| (at, start) <= (line, track));
        after
            .checked_sub(1)
            .map(|found| list[found])
            .filter(|&(at, _, end, _)| at == line && track < end)
            .map(|(_, _, _, slot)| slot)
    };
    let painted = |index: usize, side| state.painted_side(index, &grid.cells[index], side);
    // The line painted on `first`'s `first_side` or else on `second`'s
    // `second_side`.
    let line = |(first, second): (Option<usize>, Option<usize>), first_side, second_side| {
        first
            .and_then(|cell| painted(cell, first_side))
            .or_else(|| second.and_then(|cell| painted(cell, second_side)))
            .filter(|(border, _)| border.width().px() > 0.0)
    };
    // The cells above and below the horizontal line on grid row line `row`
    // over column `col`.
    let across = |row: usize, col: Option<usize>| {
        let col = col.filter(|&col| col < n_cols)?;
        Some((edge_at(bottoms, row, col), edge_at(tops, row, col)))
    };
    // The cells left and right of the vertical line on grid column line
    // `col` beside row `row`.
    let beside = |col: usize, row: Option<usize>| {
        let row = row.filter(|&row| row < n_rows)?;
        Some((edge_at(rights, col, row), edge_at(lefts, col, row)))
    };
    // The lines that meet at grid point (`row`, `col`), in tie order:
    // horizontal after, vertical after, horizontal before, vertical before.
    let junction = |row: u16, col: u16| {
        let (row, col) = (usize::from(row), usize::from(col));
        let (up, left) = (row.checked_sub(1), col.checked_sub(1));
        [
            across(row, Some(col)).and_then(|cells| line(cells, Bottom, Top)),
            beside(col, Some(row)).and_then(|cells| line(cells, Right, Left)),
            across(row, left).and_then(|cells| line(cells, Bottom, Top)),
            beside(col, up).and_then(|cells| line(cells, Right, Left)),
        ]
    };
    let winner = |lines: [Option<(ComputedBorder, u32)>; 4]| {
        lines
            .iter()
            .enumerate()
            .filter_map(|(rank, line)| line.map(|line| (rank, line)))
            .min_by(|(rank_a, (a, origin_a)), (rank_b, (b, origin_b))| {
                b.width()
                    .px()
                    .total_cmp(&a.width().px())
                    .then(border_style_rank(b.style()).cmp(&border_style_rank(a.style())))
                    .then(origin_a.cmp(origin_b))
                    .then(rank_a.cmp(rank_b))
            })
            .map(|(rank, (border, _))| (rank, border))
    };
    // Each junction is resolved once for the up to four cells that meet
    // there: its winning line
    let mut winners = std::collections::HashMap::new();
    // The owner of a corner whose horizontal side is line `horizontal` and
    // vertical side line `vertical` of its junction.
    // and the width of its widest horizontal line.
    let mut owner = |row: u16, col: u16, horizontal: usize, vertical: usize| {
        let (won, height) = *winners.entry((row, col)).or_insert_with(|| {
            let lines = junction(row, col);
            let height = [lines[0], lines[2]]
                .iter()
                .flatten()
                .map(|(border, _)| border.width().px())
                .fold(0.0_f32, f32::max);
            (winner(lines), height)
        });
        let owner = match won {
            Some((rank, _)) if rank == horizontal => CornerOwner::Horizontal,
            Some((rank, _)) if rank == vertical => CornerOwner::Vertical,
            Some((_, border)) => CornerOwner::Neither(border),
            None => CornerOwner::Horizontal,
        };
        (owner, height)
    };
    let last_row = u16::try_from(grid.rows.len()).unwrap_or(u16::MAX);
    let mut corners = Vec::with_capacity(grid.cells.len());
    for cell in &grid.cells {
        let top = cell.row;
        let bottom = cell.row.saturating_add(cell.row_span).min(last_row);
        let left = cell.col_start;
        let right = cell
            .col_start
            .saturating_add(cell.col_span)
            .min(grid.n_cols);
        let (top_left, top_left_height) = owner(top, left, 0, 1);
        let (top_right, top_right_height) = owner(top, right, 2, 1);
        let (bottom_right, bottom_right_height) = owner(bottom, right, 2, 3);
        let (bottom_left, bottom_left_height) = owner(bottom, left, 0, 3);
        corners.push((
            cell.node_id,
            CollapsedCorners {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
                junction_heights: [
                    top_left_height,
                    top_right_height,
                    bottom_right_height,
                    bottom_left_height,
                ],
            },
        ));
    }
    for (node_id, corners) in corners {
        state.set_corners(node_id, corners);
    }
}

/// Resolve the borders of `grid` (CSS 2.1 §17.6.2.1): rows against their
/// cells, adjoining cells against each other, the cells against their row
/// groups, columns and column groups, and edge cells against the table. With
/// `columns_removed`, `grid` is the table's grid without its collapsed
/// columns.
fn resolve_collapsed_borders(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    index: &CellIndex,
    (table_idx, columns_removed): (usize, bool),
) {
    #[cfg(test)]
    BORDER_RESOLUTIONS.with(|count| count.set(count.get() + 1));
    resolve_collapsed_row_borders(doc, state, grid);
    resolve_collapsed_cell_borders(doc, state, grid, index);
    let columns = column_parts(doc, table_idx, grid, columns_removed);
    resolve_collapsed_part_borders(doc, state, grid, &columns);
    resolve_collapsed_table_edges(doc, state, grid, table_idx);
    if state.frame().is_horizontal() {
        resolve_collapsed_corners(state, grid);
    }
}

/// Resolve the borders of `grid` and center them on its grid lines: each
/// cell takes half of each line it lies on, and the table keeps the outer
/// halves of the lines along its edges ([`BorderState::centered_outer`]).
fn resolve_centered_borders(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    index: &CellIndex,
    table_idx: usize,
    basis: Option<f32>,
) {
    #[cfg(test)]
    BORDER_RESOLUTIONS.with(|count| count.set(count.get() + 1));
    resolve_collapsed_row_borders(doc, state, grid);
    resolve_collapsed_cell_borders(doc, state, grid, index);
    resolve_collapsed_part_borders(doc, state, grid, &column_parts(doc, table_idx, grid, false));
    let metrics = state.centered_metrics_before_table_edges(doc, grid, table_idx, basis);
    resolve_collapsed_table_edges(doc, state, grid, table_idx);
    if state.frame().is_horizontal() {
        resolve_collapsed_corners(state, grid);
    }
    state.install_centered_metrics(metrics);
}

/// The two border states of a table with collapsed columns in the collapsed
/// borders model. The columns that collapse still set the widths the rows are
/// measured at, so the rows are measured with the borders every column in
/// place gives the cells, and the cells are laid out with the borders the
/// columns that remain give them.
#[derive(Debug)]
struct ColumnsInPlace {
    overlap_width: f32,
    /// [`CollapsedLines::inline_border_width`] with every column in place.
    border_width: f32,
    /// [`CollapsedLines::row_overlaps`] of the cells with the borders `in_place`
    /// gives them, between each pair of consecutive rows that are not
    /// collapsed. The rows keep the heights the cells of a collapsed column
    /// gave them, and those cells share their row lines, which the grid that
    /// remains does not overlap.
    row_overlaps: Vec<f32>,
    /// The borders the cells are measured with: the inline sides they have
    /// with every column in place, and for the cells that remain the block
    /// sides the rest of the layout counts, which are those of the grid that
    /// remains.
    in_place: BorderState,
    /// The borders with the collapsed columns left out.
    remaining: BorderState,
}

impl ColumnsInPlace {
    /// `in_place` and `border_width` are what the grid with every column of
    /// `grid` resolved to ([`border_width_with_columns_in_place`]); `shown`
    /// has been resolved since, so the cells now have the borders of the grid
    /// that remains.
    fn new(
        shown: &TableGrid,
        border_width: f32,
        overlap_width: f32,
        mut in_place: BorderState,
        remaining: BorderState,
    ) -> Self {
        let remains: std::collections::HashSet<_> =
            shown.cells.iter().map(|cell| cell.node_id).collect();
        for cell in &mut in_place.cells {
            if remains.contains(&cell.node_id) {
                let kept = remaining
                    .cell(cell.node_id)
                    .expect("both states retain every original cell");
                cell.widths.top = kept.widths.top;
                cell.widths.bottom = kept.widths.bottom;
            }
        }
        Self {
            border_width,
            overlap_width,
            row_overlaps: Vec::new(),
            in_place,
            remaining,
        }
    }

    /// Set the overlaps between the rows that are not in `collapsed_rows`
    /// from the borders the cells are measured with: a cell that remains
    /// keeps the block borders of the grid that remains, so it shares with the
    /// cells of a collapsed column only the line it has itself. Overlapping by
    /// the line the cells would share with every column in place would take
    /// more from a row than the cell was measured with.
    fn with_row_overlaps(
        mut self,
        doc: &Document,
        grid: &TableGrid,
        collapsed_rows: &[bool],
        table_border: &Edges<f32>,
        basis: Option<f32>,
    ) -> Self {
        let rows_shown = without_collapsed_rows(grid, collapsed_rows);
        if rows_shown.rows.is_empty() {
            return self;
        }
        let index = CellIndex::new(&rows_shown);
        self.row_overlaps = compute_collapsed_lines(
            doc,
            &self.in_place,
            &rows_shown,
            &index,
            table_border,
            basis,
        )
        .row_overlaps;
        self
    }

    /// Raise the overlap after each row of `row_overlaps` to the line the cells
    /// of the collapsed columns share there, between the rows in `kept_rows`.
    /// The rows keep the heights those cells gave them, so they keep the lines
    /// the cells share as well.
    fn raise_row_overlaps(&self, kept_rows: &[usize], row_overlaps: &mut [f32]) {
        for (line, rows) in self.row_overlaps.iter().zip(kept_rows.windows(2)) {
            row_overlaps[rows[0]] = row_overlaps[rows[0]].max(*line);
        }
    }

    /// Measure again each cell whose borders differ between the two states,
    /// with the borders it keeps: the measure of the rows broke its lines at
    /// borders it no longer has, so neither its lines, its height nor its
    /// baseline are those it is laid out and aligned by. The rows keep the
    /// heights they were measured at.
    fn measure_changed_cells(
        &self,
        doc: &mut LayoutSession<'_>,
        grid: &mut TableGrid,
        column_widths: &[f32],
        spacing: (f32, f32),
    ) -> Result<(), raikiri_traits::LayoutError> {
        for cell in &mut grid.cells {
            if self.in_place.used_widths(cell.node_id) != self.remaining.used_widths(cell.node_id) {
                let columns = cell_column_range(cell, column_widths.len())?;
                let width = spanned_size(&column_widths[columns], spacing.0);
                measure_cell(doc, cell, width);
            }
        }
        Ok(())
    }
}

/// Run `measure` with the borders every column in place gives the cells, when
/// columns collapse, and leave the cells with the borders of the columns that
/// remain.
fn measured_in_place<R>(
    doc: &mut LayoutSession<'_>,
    columns: Option<&ColumnsInPlace>,
    measure: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    let Some(columns) = columns else {
        return measure(doc);
    };
    border_scopes::with_temporary_borders(doc, &columns.in_place, measure)
}

#[cfg(test)]
fn snapshot_borders(doc: &LayoutSession<'_>, grid: &TableGrid) -> BorderState {
    BorderState::retained(doc, grid)
}

/// The inline-axis width that collapsed borders take from the table while
/// every column of `grid` is in place ([`CollapsedLines::inline_border_width`]
/// of the grid with those columns), and the borders the cells then have.
/// `collapsed_rows` stay out, as they do when the columns are shown.
///
/// Columns that collapse are still measured at the widths they had before,
/// and those widths depend on the borders they had too, so this resolves
/// the grid with the columns in it. Cells that remain in `shown` are returned
/// to their unresolved borders afterwards, for the caller to resolve `shown`;
/// the cells of the collapsed columns keep the borders they resolved to, which
/// they are measured with.
fn border_width_with_columns_in_place(
    doc: &LayoutSession<'_>,
    state: &mut BorderState,
    grid: &TableGrid,
    collapsed_rows: &[bool],
    shown: &TableGrid,
    table_idx: usize,
    metrics: (&Edges<f32>, Option<f32>),
) -> (f32, f32, BorderState) {
    let (table_border, basis) = metrics;
    let rows_shown = without_collapsed_rows(grid, collapsed_rows);
    if rows_shown.rows.is_empty() {
        // Nothing shows, so no cell border meets the table's own.
        state.reset_authored(doc, grid);
        let width = state
            .centered_outer()
            .map_or(table_border.left + table_border.right, |outer| {
                outer.left + outer.right
            });
        return (width, 0.0, state.clone());
    }
    let index = CellIndex::new(&rows_shown);
    state.reset_authored(doc, grid);
    resolve_collapsed_borders(doc, state, &rows_shown, &index, (table_idx, false));
    let lines = compute_collapsed_lines(doc, state, &rows_shown, &index, table_border, basis);
    let in_place = state.clone();
    state.reset_authored(doc, shown);
    (
        lines.inline_border_width(),
        lines.col_overlaps.iter().sum(),
        in_place,
    )
}

fn compute_collapsed_lines(
    doc: &Document,
    state: &BorderState,
    grid: &TableGrid,
    index: &CellIndex,
    table_border: &Edges<f32>,
    basis: Option<f32>,
) -> CollapsedLines {
    if let Some(outer) = state.centered_outer() {
        // Every line is centered on its grid line: the cells take the inner
        // halves, so the tracks meet without overlap, and the table keeps the
        // outer halves.
        return CollapsedLines {
            col_overlaps: vec![0.0; usize::from(grid.n_cols).saturating_sub(1)],
            row_overlaps: vec![0.0; grid.rows.len().saturating_sub(1)],
            outer_left: outer.left,
            outer_right: outer.right,
            outer_top: outer.top,
            outer_bottom: outer.bottom,
        };
    }
    // The state keeps its sides in the frame of the grid, so the table's own
    // border enters on those sides and the outer widths leave turned around
    // again.
    let frame = state.frame();
    let lines =
        collapsed_lines_in_frame(doc, state, grid, index, &frame.edges(*table_border), basis);
    let outer = frame.physical_edges(Edges {
        top: lines.outer_top,
        right: lines.outer_right,
        bottom: lines.outer_bottom,
        left: lines.outer_left,
    });
    CollapsedLines {
        outer_left: outer.left,
        outer_right: outer.right,
        outer_top: outer.top,
        outer_bottom: outer.bottom,
        ..lines
    }
}

fn collapsed_lines_in_frame(
    _doc: &Document,
    state: &BorderState,
    grid: &TableGrid,
    index: &CellIndex,
    table_border: &Edges<f32>,
    basis: Option<f32>,
) -> CollapsedLines {
    let n = grid.n_cols as usize;
    let m = grid.rows.len();

    // Per-cell border cache (row-major over grid.cells).
    let borders: Vec<Edges<f32>> = grid
        .cells
        .iter()
        .map(|c| {
            state
                .cell(c.node_id)
                .expect("line cell belongs to border state")
                .widths
                .map(|width| resolve_length(width, basis))
        })
        .collect();

    if let Some(segments) = index.boundary_segments(grid) {
        let mut lines = CollapsedLines {
            col_overlaps: vec![0.0; n.saturating_sub(1)],
            row_overlaps: vec![0.0; m.saturating_sub(1)],
            outer_left: f32::INFINITY,
            outer_right: f32::INFINITY,
            outer_top: f32::INFINITY,
            outer_bottom: f32::INFINITY,
        };
        for segment in &segments.vertical {
            let a = segment.leading;
            let b = segment.trailing;
            let left = &grid.cells[a];
            let right = &grid.cells[b];
            if segment.boundary == 0 {
                if left.col_start == 0 {
                    lines.outer_left = lines.outer_left.min(borders[a].left);
                }
            } else if segment.boundary == n {
                if usize::from(left.col_start + left.col_span) == n {
                    lines.outer_right = lines.outer_right.min(borders[a].right);
                }
            } else if usize::from(left.col_start + left.col_span) == segment.boundary
                && usize::from(right.col_start) == segment.boundary
            {
                let overlap = &mut lines.col_overlaps[segment.boundary - 1];
                *overlap = f32_max_compat(*overlap, borders[a].right.min(borders[b].left));
            }
        }
        for segment in &segments.horizontal {
            let a = segment.leading;
            let b = segment.trailing;
            if usize::from(grid.cells[a].row) + usize::from(grid.cells[a].row_span)
                == segment.boundary
                && usize::from(grid.cells[b].row) == segment.boundary
            {
                let overlap = &mut lines.row_overlaps[segment.boundary - 1];
                *overlap = f32_max_compat(*overlap, borders[a].bottom.min(borders[b].top));
            }
        }
        // Keep the original placement order and visibility rules at these edges.
        for (pos, cell) in grid.cells.iter().enumerate() {
            if cell.row == 0 {
                lines.outer_top = lines.outer_top.min(borders[pos].top);
            }
        }
        for (pos, cell) in grid.cells.iter().enumerate() {
            if m > 0 && usize::from(cell.row) + usize::from(cell.row_span) == m {
                lines.outer_bottom = lines.outer_bottom.min(borders[pos].bottom);
            }
        }
        lines.extend_beyond_edge_cells(table_border);
        return lines;
    }

    // Vertical boundaries 0..=n. Boundary i separates column i-1 and i;
    // the collapsed line is the max of adjoining borders, and the overlap
    // (absorbed width) is the row-wise max of the pairwise min.
    let mut col_overlaps = vec![0.0f32; n.saturating_sub(1)];
    let mut outer_left = f32::INFINITY;
    let mut outer_right = f32::INFINITY;
    for i in 0..=n {
        if i == 0 {
            for r in 0..m {
                if let Some((pos, c)) = cell_at(grid, index, r as u16, 0)
                    && c.col_start == 0
                {
                    outer_left = outer_left.min(borders[pos].left);
                }
            }
        } else if i == n {
            for r in 0..m {
                if let Some((pos, c)) = cell_at(grid, index, r as u16, (n as u16).saturating_sub(1))
                    && c.col_start + c.col_span == n as u16
                {
                    outer_right = outer_right.min(borders[pos].right);
                }
            }
        } else {
            let mut ov = 0.0f32;
            for r in 0..m {
                let left = cell_at(grid, index, r as u16, (i as u16).saturating_sub(1))
                    .filter(|(_, c)| c.col_start + c.col_span == i as u16);
                let right = cell_at(grid, index, r as u16, i as u16)
                    .filter(|(_, c)| c.col_start == i as u16);
                if let (Some((a, _)), Some((b, _))) = (left, right) {
                    let (ra, lb) = (borders[a].right, borders[b].left);
                    ov = f32_max_compat(ov, ra.min(lb));
                }
            }
            col_overlaps[i - 1] = ov;
        }
    }

    // Horizontal boundaries 0..=m, symmetric.
    let mut row_overlaps = vec![0.0f32; m.saturating_sub(1)];
    let mut outer_top = f32::INFINITY;
    let mut outer_bottom = f32::INFINITY;
    for j in 0..=m {
        if j == 0 {
            for (pos, _) in grid.cells.iter().enumerate().filter(|(_, c)| c.row == 0) {
                outer_top = outer_top.min(borders[pos].top);
            }
        } else if j == m {
            for (pos, _) in grid
                .cells
                .iter()
                .enumerate()
                .filter(|(_, c)| c.row as usize + c.row_span as usize == m)
            {
                outer_bottom = outer_bottom.min(borders[pos].bottom);
            }
        } else {
            let mut ov = 0.0f32;
            for i in 0..n {
                let above = cell_at(grid, index, (j as u16).saturating_sub(1), i as u16)
                    .filter(|(_, c)| c.row as usize + c.row_span as usize == j);
                let below =
                    cell_at(grid, index, j as u16, i as u16).filter(|(_, c)| c.row as usize == j);
                if let (Some((a, _)), Some((b, _))) = (above, below) {
                    let (ba, tb) = (borders[a].bottom, borders[b].top);
                    ov = f32_max_compat(ov, ba.min(tb));
                }
            }
            row_overlaps[j - 1] = ov;
        }
    }

    let mut lines = CollapsedLines {
        col_overlaps,
        row_overlaps,
        outer_left,
        outer_right,
        outer_top,
        outer_bottom,
    };
    lines.extend_beyond_edge_cells(table_border);
    lines
}

#[cfg(test)]
mod tests;
