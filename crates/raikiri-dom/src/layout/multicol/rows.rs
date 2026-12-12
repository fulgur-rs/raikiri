//! Rows of columns: `column-height` and `column-wrap` (CSS Multi-column
//! Layout 2 §3).
//!
//! `column-height` gives the columns of a horizontal multicol container a
//! block size of their own, whatever the height of the container. With
//! `column-wrap: wrap` (or `auto`, which wraps when there is a column height)
//! the columns that do not fit in one row of `column-count` columns go on in
//! a new row below it, `row-gap` further down; without a column height the
//! rows of a wrapping container take the height of its content box, or, when
//! that is not definite, end only where forced breaks fill a row.
//!
//! As in Chromium, the rows stand at fixed offsets: row `k` of columns
//! `column-height` long starts `k` times that length plus the row gap from
//! the top of the content box, like the pages of a fragmentation context.
//! What a spanner (`column-span: all`) takes comes out of the room of the row
//! it is in: a spanner that does not fit what is left of a row that holds
//! content goes whole to the start of the next one, and the content after a
//! spanner goes on in the room the spanner leaves in its row, or in the next
//! row. The content before a spanner, and the content of the last row unless
//! `column-fill: auto`, balance their columns. A container that does not
//! wrap keeps one row and adds columns past its inline end.
//!
//! The stream of children is the one the vertical strategy breaks (see
//! [`super::stream`]); a box that only holds blocks puts them in its place,
//! spanners included. Containers with other content keep the ordinary
//! multicol layout.

use super::stream::*;
use super::*;
use crate::fragment::{ColumnRows, FragmentRect, LayoutFragment};
use crate::node::MulticolTextFragment;
use raikiri_style::property::{BreakBetween, BreakInside};

#[cfg(test)]
mod tests;

/// The least length a column takes from the stream, as in Chromium: a
/// column of no height still holds a pixel of its content.
const MIN_PROGRESS: f32 = 1.0;

/// A piece of an item, where the rows put it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    /// The piece, with its column within its row in `piece.column`.
    piece: Piece,
    /// Where the piece's column starts, along the block axis from the top
    /// of the content box.
    start: f32,
    /// The row the piece is in, among those of [`Arrangement::rows`].
    row: usize,
}

/// A row of columns, or a spanner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowBox {
    /// Where the row starts, from the top of the content box.
    start: f32,
    /// The block size of its columns, or of the spanner with its margins.
    length: f32,
    /// The number of its first column among those of the container, which
    /// names the fragmentainer of each of its columns.
    first_column: usize,
    /// The columns it holds.
    columns: usize,
}

/// Where the rows put the stream of a container.
#[derive(Debug, Default, PartialEq)]
struct Arrangement {
    placed: Vec<Placed>,
    rows: Vec<RowBox>,
    /// Where the content of the container ends, from the top of its content
    /// box.
    end: f32,
}

/// How the rows of a container break the stream.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rows {
    /// The number of columns in a row.
    count: usize,
    /// The block size of the columns, `None` when nothing bounds it.
    height: Option<f32>,
    /// Whether a full row goes on in a new row below it.
    wrap: bool,
    /// The gap between two rows.
    gap: f32,
    /// Whether the last row fills its columns in turn (`column-fill: auto`)
    /// rather than balance them.
    fills: bool,
}

impl Arrangement {
    /// Record the `pieces` of the run of items that starts at `first`, whose
    /// columns are numbered across rows of `count`, from the row `rows`
    /// gives each by that number.
    fn record(
        &mut self,
        first: usize,
        pieces: &[Piece],
        count: usize,
        rows: &dyn Fn(usize) -> (f32, f32),
    ) {
        let taken = columns_taken(pieces);
        let base = self.rows.len();
        let mut column = self
            .rows
            .last()
            .map_or(0, |row| row.first_column + row.columns);
        for row in 0..taken.div_ceil(count) {
            let (start, length) = rows(row);
            let columns = (taken - row * count).min(count);
            self.rows.push(RowBox {
                start,
                length,
                first_column: column,
                columns,
            });
            column += columns;
        }
        self.placed.extend(pieces.iter().map(|&piece| Placed {
            piece: Piece {
                item: piece.item + first,
                column: piece.column % count,
                ..piece
            },
            start: self.rows[base + piece.column / count].start,
            row: base + piece.column / count,
        }));
    }
}

/// The least length up to `limit` at which `fits` holds, trying `guess`
/// first: the even share of the content, which holds when breaks allow it.
fn least_length(fits: &dyn Fn(f32) -> bool, guess: f32, limit: f32) -> f32 {
    if !fits(limit) {
        return limit;
    }
    let guess = guess.clamp(0.0, limit);
    if fits(guess) {
        return guess;
    }
    let (mut low, mut high) = (guess, limit);
    for _ in 0..BALANCE_STEPS {
        if high - low <= 1.0 / 64.0 {
            break;
        }
        let middle = (low + high) / 2.0;
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Where the rows `rows` put `items`.
fn arrange(items: &[Item], rows: Rows) -> Arrangement {
    let mut out = Arrangement::default();
    let mut cursor = 0.0f32;
    let mut index = 0usize;
    // The block-end margin of the spanner just placed.
    let mut spanner_end_margin = None;
    // The block-end edge of the row the content last went in.
    let mut row_end = 0.0f32;
    while index < items.len() {
        let item = &items[index];
        if item.spanner {
            let (mut before, after) = item.block_margins;
            // The margins of adjoining spanners collapse.
            if let Some(previous) = spanner_end_margin {
                cursor -= previous;
                before = collapse(previous, before);
            }
            let size = before + item.block_size() + after;
            if let Some(height) = rows.height {
                let (start, end) = row_around(cursor, height, rows);
                // A spanner that an earlier one left in the gap after a row
                // starts the next row, and so does one that the rest of a
                // row holding content does not hold.
                if cursor < start {
                    cursor = start;
                } else if cursor > start + EPSILON && cursor + size > end + EPSILON && rows.wrap {
                    cursor = start + height + rows.gap;
                }
                row_end = row_end.max(row_around(cursor, height, rows).1);
            }
            out.rows.push(RowBox {
                start: cursor,
                length: size,
                first_column: out
                    .rows
                    .last()
                    .map_or(0, |row| row.first_column + row.columns),
                columns: 1,
            });
            out.placed.push(Placed {
                piece: Piece {
                    item: index,
                    column: 0,
                    top: before,
                    size: item.block_size(),
                    origin: before,
                    lines: None,
                    row: 0,
                },
                start: cursor,
                row: out.rows.len() - 1,
            });
            cursor += size;
            spanner_end_margin = Some(after);
            index += 1;
            continue;
        }
        spanner_end_margin = None;
        let end = index
            + items[index..]
                .iter()
                .position(|item| item.spanner)
                .unwrap_or(items.len() - index);
        let segment = &items[index..end];
        // The content before a spanner balances its columns, and so does the
        // last row unless the columns fill in turn.
        let balances = end < items.len() || !rows.fills;
        match rows.height {
            Some(height) => {
                let (start, mut end_of_row) = row_around(cursor, height, rows);
                // Content that a spanner left in the gap after a row starts
                // the next row, and so does content that finds no room left
                // in its row.
                if cursor < start {
                    cursor = start;
                } else if rows.wrap && cursor > start + EPSILON && cursor >= end_of_row - EPSILON {
                    cursor = start + height + rows.gap;
                    end_of_row = cursor + height;
                }
                let first = (end_of_row - cursor).max(0.0);
                let count = rows.count;
                let length = |column: usize| {
                    if !rows.wrap || column < count {
                        first
                    } else {
                        height
                    }
                };
                let breaking = |column: usize| length(column).max(MIN_PROGRESS);
                let (greedy, _) = place_in(segment, &breaking);
                let taken = columns_taken(&greedy);
                // The row the segment ends in, and the columns it may take.
                let (last, room) = if rows.wrap {
                    ((taken - 1) / count, ((taken - 1) / count + 1) * count)
                } else {
                    (0, count)
                };
                let mut last_length = length(last * count);
                let pieces = if balances && taken <= room {
                    let prefix = last * count;
                    let shared: f32 = greedy
                        .iter()
                        .filter(|piece| piece.column >= prefix)
                        .map(|piece| piece.size)
                        .sum();
                    let lengths = |balanced: f32| {
                        move |column: usize| {
                            if rows.wrap && column < prefix {
                                breaking(column)
                            } else {
                                balanced.max(MIN_PROGRESS)
                            }
                        }
                    };
                    let fits = |balanced: f32| {
                        columns_taken(&place_in(segment, &lengths(balanced)).0) <= room
                    };
                    // The last row is no shorter than its lines, the orphans
                    // and widows of its paragraphs, and a box that avoids
                    // breaks inside it or that nothing breaks, where a row
                    // holds that.
                    let first_in_row = greedy
                        .iter()
                        .find(|piece| piece.column >= prefix)
                        .map_or(segment.len(), |piece| piece.item);
                    // The segment's first item keeps its block-start
                    // margin; a column break truncates any later one.
                    let in_row = &segment[first_in_row..];
                    let keeps_margin = first_in_row == 0;
                    let leading = in_row
                        .first()
                        .filter(|_| keeps_margin)
                        .map_or(0.0, |item| item.block_margins.0);
                    let whole = in_row
                        .iter()
                        .enumerate()
                        .filter(|(_, item)| item.monolithic)
                        .map(|(index, item)| {
                            item.block_size() + if index == 0 { leading } else { 0.0 }
                        })
                        .fold(least_column_length(in_row, keeps_margin), f32::max);
                    let guess = (shared / count as f32).max(whole);
                    last_length = least_length(&fits, guess, last_length);
                    place_in(segment, &lengths(last_length)).0
                } else {
                    greedy
                };
                let row_start = |row: usize| {
                    if row == 0 {
                        cursor
                    } else {
                        start_of_row(cursor, height, rows) + row as f32 * (height + rows.gap)
                    }
                };
                let row_count = if rows.wrap {
                    columns_taken(&pieces).div_ceil(count)
                } else {
                    1
                };
                let unwrapped = (!rows.wrap).then(|| columns_taken(&pieces).max(1));
                out.record(index, &pieces, unwrapped.unwrap_or(count), &|row| {
                    let length = if row + 1 == row_count {
                        last_length
                    } else {
                        length(row * count)
                    };
                    (row_start(row), length)
                });
                let last_start = row_start(row_count - 1);
                row_end = row_end.max(if row_count == 1 {
                    end_of_row
                } else {
                    last_start + height
                });
                cursor = last_start + last_length;
            }
            None => {
                // Nothing bounds the columns: forced breaks fill the rows,
                // `count` runs of content to a row.
                let mut from = 0usize;
                for group in forced_runs(segment, rows.count) {
                    let group_items = &segment[from..group];
                    let ends = unbroken_column_ends(group_items);
                    // A row that its forced breaks fill takes its longest
                    // run, as does the last row when it does not balance.
                    let length = if !balances || ends.len() >= rows.count {
                        ends.into_iter().fold(0.0, f32::max)
                    } else {
                        balanced_height(group_items, rows.count, None)
                    };
                    if from > 0 {
                        cursor += rows.gap;
                    }
                    let (pieces, _) = place(group_items, length.max(MIN_PROGRESS));
                    let start = cursor;
                    out.record(index + from, &pieces, rows.count, &|_| (start, length));
                    cursor += length;
                    from = group;
                }
                row_end = cursor;
            }
        }
        index = end;
    }
    // A container that does not wrap is as tall as its columns, whatever
    // overflows them after a spanner, as in Chromium.
    out.end = match rows.height {
        Some(height) if !rows.wrap => height,
        _ => cursor.max(row_end),
    };
    out
}

/// The start of the row of columns `height` long that holds `offset`, or of
/// the next one when `offset` lies in the gap after a row.
fn start_of_row(offset: f32, height: f32, rows: Rows) -> f32 {
    if !rows.wrap {
        return 0.0;
    }
    let pitch = height + rows.gap;
    if pitch <= EPSILON {
        return offset.max(0.0);
    }
    let row = ((offset + EPSILON) / pitch).floor().max(0.0);
    let start = row * pitch;
    // An offset in the gap after a row belongs to the next row.
    if offset > start + height + EPSILON {
        start + pitch
    } else {
        start
    }
}

/// The start and the end of the row [`start_of_row`] finds for `offset`.
fn row_around(offset: f32, height: f32, rows: Rows) -> (f32, f32) {
    let start = start_of_row(offset, height, rows);
    (start, start + height)
}

/// The ends of the runs of `items` that rows of `count` columns hold when
/// only forced breaks end the columns: one end after each `count` runs, and
/// the end of the items.
fn forced_runs(items: &[Item], count: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut runs = 1usize;
    for index in 1..items.len() {
        if items[index].break_before || items[index - 1].break_after {
            if runs == count {
                ends.push(index);
                runs = 1;
            } else {
                runs += 1;
            }
        }
    }
    ends.push(items.len());
    ends
}

/// Whether `index` is a horizontal multicol container whose rows of columns
/// this strategy lays out, with the children it places.
pub(super) fn supported(tree: &LayoutSession<'_>, index: usize) -> Option<Vec<usize>> {
    let style = tree.nodes[index].multicol?;
    if !style.rows.is_active()
        || !style.horizontal
        || tree.nodes[index].used_writing_mode.is_vertical()
        || !tree.context.fragmentation_stack.is_empty()
        || multicol_has_out_of_flow_descendant(tree, index)
        || multicol_has_nested_descendant(tree, index)
        // The container's own lines would need a paragraph of their own.
        || layout_node(tree, index).ifc.is_some()
        || style_of(tree, index).aspect_ratio().is_some()
    {
        return None;
    }
    let mut placed = Vec::new();
    let mut floated = false;
    let accepts = Accepts {
        spanners_in_wrappers: true,
        block_axis_is_y: true,
    };
    for child in flow_children(tree, index) {
        place_child(
            tree,
            index,
            child,
            (true, accepts),
            (&mut placed, &mut floated),
        )?;
    }
    // A float stands beside the content of its column, which this strategy
    // does not place.
    (!floated && !placed.is_empty()).then_some(placed)
}

/// The used rows of the container: its column height, or, for a container
/// that wraps without one, the height of its content box when that is
/// definite.
fn used_rows(rows: ColumnRows, content_height: Option<f32>, count: usize, fills: bool) -> Rows {
    let gap = (rows.gap
        + rows.gap_percent.map_or(0.0, |percent| {
            content_height.unwrap_or(0.0) * percent / 100.0
        }))
    .max(0.0);
    Rows {
        count,
        height: rows.height.or(content_height),
        wrap: rows.wrap,
        gap,
        fills,
    }
}

/// Lay out the multicol container `node_id`, whose rows of columns
/// [`supported`] takes, with its `children`; `None` where its content turns
/// out to be beyond this strategy, which leaves the container to the other
/// ones.
pub(super) fn layout(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    style: MulticolStyle,
    children: &[usize],
) -> Option<LayoutOutput> {
    let index = usize::from(node_id);
    let perform = inputs.run_mode == RunMode::PerformLayout;
    // A measure lays the paragraphs out again, which forgets where the last
    // layout placed their lines in the columns; the measure puts that back.
    let placements: Vec<LinePlacement> = if perform {
        Vec::new()
    } else {
        children
            .iter()
            .filter_map(|&child| {
                let root = tree.nodes[child].ifc.as_ref()?;
                Some((
                    child,
                    root.multicol_fragments.clone(),
                    root.multicol_fragment_origins_recorded,
                    root.multicol_fragment_physical_offsets,
                    root.multicol_piece_extents.clone(),
                    root.columns_last_baseline,
                ))
            })
            .collect()
    };
    // The block layout of the container sizes its border box and finds the
    // static positions of its own out-of-flow boxes, which leave the columns.
    let (mut output, oof_deferred) =
        crate::layout::dispatch::block_layout_deferring_local_oof(tree, node_id, inputs, None);
    let css = style_of(tree, index);
    let parent_width = inputs.parent_size.width;
    let basis = parent_width.unwrap_or(output.size.width).max(0.0);
    let insets = container_insets(tree, index, basis);
    let content_width = (output.size.width - insets.left - insets.right).max(0.0);
    let vertical_edges = insets.top + insets.bottom;
    // The height of the content box when it does not follow the content.
    let authored = if style.height_definite {
        multicol_definite_dimension(tree, css.size().height, inputs.parent_size.height).map(
            |height| {
                multicol_authored_content_height(
                    tree,
                    index,
                    height,
                    parent_width,
                    output.size.width,
                )
            },
        )
    } else {
        None
    };
    let content_height = authored.or_else(|| {
        inputs
            .known_dimensions
            .height
            .filter(|_| inputs.known_dimensions_are_definite.height)
            .map(|height| (height - vertical_edges).max(0.0))
    });
    // A maximum height bounds the rows in ways this strategy does not follow.
    let maximum = multicol_definite_dimension(
        tree,
        css.max_size().height.into(),
        inputs.parent_size.height,
    );
    if maximum.is_some() && content_height.is_none() && style.rows.height.is_none() {
        restore(tree, placements);
        return None;
    }
    let content_box = |height: f32| {
        if css.box_sizing() == TaffyBoxSizing::BorderBox {
            (height - vertical_edges).max(0.0)
        } else {
            height
        }
    };
    let minimum = multicol_definite_dimension(
        tree,
        css.min_size().height.into(),
        inputs.parent_size.height,
    )
    .map_or(0.0, content_box);
    // The rows overflow a container that a maximum height holds shorter.
    let maximum = maximum.map_or(f32::INFINITY, content_box);
    // An authored height obeys the minimum and the maximum too.
    let content_height = authored
        .map(|height| height.min(maximum).max(minimum))
        .or(content_height);
    let Some(context) = FragmentationContext::resolve(content_width, None, style) else {
        restore(tree, placements);
        return None;
    };
    let column_width = context.column_width;
    let fills = style.column_fill == ColumnFillValue::Auto;
    let rows = used_rows(
        style.rows,
        content_height.filter(|_| style.rows.wrap),
        context.column_count,
        fills,
    );

    let mut items = Vec::with_capacity(children.len());
    for &child in children {
        let Some(item) = column_item(
            tree,
            index,
            child,
            (column_width, content_width),
            content_height,
        ) else {
            restore(tree, placements);
            return None;
        };
        items.push(item);
    }
    // Where a spanner goes in rows that nothing bounds is not known.
    if rows.height.is_none() && items.iter().any(|item| item.spanner) {
        restore(tree, placements);
        return None;
    }
    let arrangement = arrange(&items, rows);
    let content_block = content_height.unwrap_or_else(|| arrangement.end.min(maximum).max(minimum));
    let size = Size {
        width: output.size.width,
        height: inputs
            .known_dimensions
            .height
            .unwrap_or(content_block + vertical_edges),
    };
    output.size = size;
    if !perform {
        restore(tree, placements);
        return Some(output);
    }
    let reach = record(tree, index, (&items, &arrangement), context, insets, size)?;
    output.scrollable_overflow_rect = reach;
    output.overflow_origin = crate::layout::protocol::OverflowOrigin::Physical;
    if oof_deferred {
        crate::layout::dispatch::finish_block_local_oof(tree, node_id, &inputs, &mut output);
    }
    Some(output)
}

/// Where the last layout placed the lines of a paragraph in the columns:
/// the paragraph and what its root records of that.
type LinePlacement = (
    usize,
    Option<Vec<MulticolTextFragment>>,
    bool,
    bool,
    Vec<Option<(f32, f32)>>,
    Option<Option<f32>>,
);

/// Put back the line placements of the paragraphs that a measure laid out
/// again (see [`layout`]).
fn restore(tree: &mut LayoutSession<'_>, placements: Vec<LinePlacement>) {
    for (child, fragments, recorded, physical, extents, baseline) in placements {
        if let Some(root) = tree.nodes[child].ifc.as_mut() {
            root.multicol_fragments = fragments;
            root.multicol_fragment_origins_recorded = recorded;
            root.multicol_fragment_physical_offsets = physical;
            root.multicol_piece_extents = extents;
            root.columns_last_baseline = baseline;
        }
    }
}

/// The child `child` of the container `index` laid out in a column
/// `column_width` wide, or across the content box `content_width` wide for
/// a spanner, as an item of the stream. `content_height` is the height of
/// the content box when it is definite, which percentages of a block size
/// resolve against.
fn column_item(
    tree: &mut LayoutSession<'_>,
    index: usize,
    child: usize,
    (column_width, content_width): (f32, f32),
    content_height: Option<f32>,
) -> Option<Item> {
    let spanner = spanning::is_spanner(tree, child);
    let room = if spanner { content_width } else { column_width };
    let child_style = style_of(tree, child);
    let margin = child_style.margin();
    let (padding, border) = (child_style.padding(), child_style.border());
    let resolve = |value: LengthPercentageAuto| value.maybe_resolve(Some(room)).unwrap_or(0.0);
    let mut margins = Edges {
        left: resolve(margin.left),
        right: resolve(margin.right),
        top: resolve(margin.top),
        bottom: resolve(margin.bottom),
    };
    let auto_margins = (margin.left.is_auto(), margin.right.is_auto());
    let lead = padding.top.resolve_or_zero(Some(room)) + border.top.resolve_or_zero(Some(room));
    let end_edge =
        padding.bottom.resolve_or_zero(Some(room)) + border.bottom.resolve_or_zero(Some(room));
    let auto_width = child_style.size().width == Dimension::auto();
    // An automatic width fills the column between the margins, within the
    // minimum and maximum widths.
    let inline_insets = padding.left.resolve_or_zero(Some(room))
        + padding.right.resolve_or_zero(Some(room))
        + border.left.resolve_or_zero(Some(room))
        + border.right.resolve_or_zero(Some(room));
    let border_box = |width: f32| {
        if child_style.box_sizing() == TaffyBoxSizing::BorderBox {
            width
        } else {
            width + inline_insets
        }
    };
    let (min_width, max_width) = (child_style.min_size().width, child_style.max_size().width);
    let filled = (room - margins.left - margins.right)
        .min(
            max_width
                .maybe_resolve(Some(room))
                .map_or(f32::INFINITY, border_box),
        )
        .max(min_width.maybe_resolve(Some(room)).map_or(0.0, border_box))
        .max(inline_insets);
    tree.nodes[child].cache.clear();
    let input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: auto_width.then_some(filled),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(room),
            height: content_height,
        },
        available_space: Size {
            width: AvailableSpace::Definite(room),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let output = tree.compute_child_layout(NodeId::from(child), input);
    // Auto margins share the room the child leaves in its column, none when
    // it overflows (CSS 2, 10.3.3).
    let free = (room - output.size.width - margins.left - margins.right).max(0.0);
    match auto_margins {
        (true, true) => (margins.left, margins.right) = (free / 2.0, free / 2.0),
        (true, false) => margins.left = free,
        (false, true) => margins.right = free,
        (false, false) => {}
    }
    let lines = if has_rendered_children(tree, child) {
        let root = layout_node(tree, child).ifc.as_ref()?;
        (root.boxes.is_empty() && root.generated_blocks.is_empty()).then_some(())?;
        let lines = root.lines.as_ref()?;
        Some(
            lines
                .lines
                .iter()
                .map(|line| {
                    let start = lead + line.block_offset();
                    (start, start + line.block_size())
                })
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    lines.as_deref().is_none_or(finite).then_some(())?;
    // An empty box lets its margins collapse through it with those of its
    // siblings, which this strategy does not do.
    if lines.is_none() && output.size.height <= 0.0 && (margins.top != 0.0 || margins.bottom != 0.0)
    {
        return None;
    }
    let node = layout_node(tree, child);
    let monolithic = node.size_containment.height;
    Some(Item {
        child,
        size: output.size,
        block: output.size.height,
        margin: margins,
        block_margins: (margins.top, margins.bottom),
        break_before: node.break_before == BreakBetween::Column,
        break_after: node.break_after == BreakBetween::Column,
        avoid_inside: matches!(
            node.break_inside,
            BreakInside::Avoid | BreakInside::AvoidColumn
        ),
        // Nothing breaks a box with size containment, as in Chromium, not
        // even between its lines.
        monolithic,
        lines: lines.filter(|_| !monolithic),
        end_edge,
        orphans: node.paragraph_orphans.max(1),
        widows: node.paragraph_widows.max(1),
        spanner,
        float: None,
        wrapper: wrapper_of(tree, index, child),
    })
}

/// Record the fragments of the container `index` and of the boxes in its
/// columns where `arrangement` puts `items`, with the rules in the gaps of
/// its rows.
fn record(
    tree: &mut LayoutSession<'_>,
    index: usize,
    (items, arrangement): (&[Item], &Arrangement),
    context: FragmentationContext,
    insets: Edges<f32>,
    size: Size<f32>,
) -> Option<Edges<f32>> {
    let column_width = context.column_width;
    let content_width = (size.width - insets.left - insets.right).max(0.0);
    let column_left = |column: usize| insets.left + context.column_offset_x(column);
    let rows = &arrangement.rows;
    tree.fragment_tree.retire_previous_roots(index);
    let container = tree.fragment_tree.try_push(LayoutFragment {
        node_id: index,
        parent: None,
        fragmentainer: 0,
        rect: FragmentRect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        },
        fragmentainer_clip: None,
        fragment_index: 0,
        fragment_count: 1,
        line_start: None,
        line_end: None,
    })?;
    let mut reach = Edges {
        left: 0.0f32,
        right: size.width,
        top: 0.0f32,
        bottom: size.height,
    };
    // A wrapper takes, in each column, the block range its blocks take there.
    let mut wrapper_ranges: Vec<(usize, usize, usize, f32, f32)> = Vec::new();
    for placed in &arrangement.placed {
        let item = &items[placed.piece.item];
        let Some(wrapper) = item.wrapper else {
            continue;
        };
        let start = placed.start + placed.piece.top;
        // A spanner splits its wrapper, which takes no room in its row: an
        // empty fragment of the wrapper holds the spanner, so that it paints
        // with the rest of the wrapper's content.
        let end = if item.spanner {
            start
        } else {
            start + placed.piece.size
        };
        let key = (wrapper, placed.row, placed.piece.column);
        match wrapper_ranges
            .iter_mut()
            .find(|range| (range.0, range.1, range.2) == key)
        {
            Some(range) => (range.3, range.4) = (range.3.min(start), range.4.max(end)),
            None => wrapper_ranges.push((wrapper, placed.row, placed.piece.column, start, end)),
        }
    }
    let mut wrapper_origins: Vec<(usize, Point<f32>)> = Vec::new();
    // The fragment of each wrapper in each column and where it stands.
    let mut wrapper_fragments: Vec<((usize, usize, usize), usize, FragmentRect)> = Vec::new();
    for (position, &(wrapper, row, column, start, end)) in wrapper_ranges.iter().enumerate() {
        let own: Vec<_> = wrapper_ranges
            .iter()
            .filter(|range| range.0 == wrapper)
            .collect();
        let fragment_index = own
            .iter()
            .position(|range| (range.1, range.2) == (row, column))
            .unwrap_or(0);
        let rect = FragmentRect {
            x: column_left(column),
            y: insets.top + start,
            width: column_width,
            height: end - start,
        };
        let record = tree.fragment_tree.try_push(LayoutFragment {
            node_id: wrapper,
            parent: Some(container),
            fragmentainer: rows[row].first_column + column,
            rect,
            fragmentainer_clip: None,
            fragment_index,
            fragment_count: own.len(),
            line_start: None,
            line_end: None,
        })?;
        wrapper_fragments.push(((wrapper, row, column), record, rect));
        if fragment_index == 0 {
            let mut layout = tree.nodes[wrapper].layout;
            layout.order = items
                .iter()
                .position(|item| item.wrapper == Some(wrapper))
                .unwrap_or(position) as u32;
            layout.size = Size {
                width: column_width,
                height: own.iter().map(|range| range.4 - range.3).sum(),
            };
            layout.padding = Edges::default();
            layout.border = Edges::default();
            layout.margin = Edges::default();
            layout.location = Point {
                x: rect.x,
                y: rect.y,
            };
            tree.set_unrounded_layout(NodeId::from(wrapper), &layout);
            wrapper_origins.push((wrapper, layout.location));
        }
    }
    for (order, item) in items.iter().enumerate() {
        let own: Vec<Placed> = arrangement
            .placed
            .iter()
            .copied()
            .filter(|placed| placed.piece.item == order)
            .collect();
        let first = *own.first()?;
        let whole = item.block_size();
        let room = if item.spanner {
            content_width
        } else {
            column_width
        };
        // Where the child stands across its column, or across the container
        // for a spanner: past its inline-start margin.
        let inline_offset = if context.rtl {
            room - item.margin.right - item.size.width
        } else {
            item.margin.left
        };
        let left_of = |placed: &Placed| {
            if item.spanner {
                insets.left
            } else {
                column_left(placed.piece.column)
            }
        };
        let mut layout = tree.nodes[item.child].layout;
        layout.order = order as u32;
        layout.size = item.size;
        let child_style = style_of(tree, item.child);
        layout.padding = child_style.padding().resolve_or_zero(Some(room));
        layout.border = child_style.border().resolve_or_zero(Some(room));
        layout.margin = item.margin;
        layout.location = Point {
            x: left_of(&first) + inline_offset,
            y: insets.top + first.start + first.piece.origin,
        };
        // A box in a wrapper stands where it does in the wrapper.
        if let Some(&(_, origin)) = wrapper_origins
            .iter()
            .find(|(wrapper, _)| Some(*wrapper) == item.wrapper)
        {
            layout.location.x -= origin.x;
            layout.location.y -= origin.y;
        }
        tree.set_unrounded_layout(NodeId::from(item.child), &layout);
        // A box broken between columns paints as the whole box clipped to
        // each column, so a paragraph draws its lines where they lie in it.
        let sliced = own.len() > 1 && (item.lines.is_some() || has_block_edge_insets(&layout));
        let mut text_fragments = Vec::new();
        for (order_in_item, placed) in own.iter().enumerate() {
            let piece = placed.piece;
            let x = left_of(placed) + inline_offset;
            // The part of the box that the piece shows in its column.
            let shown = FragmentRect {
                x,
                y: insets.top + placed.start + piece.top,
                width: item.size.width,
                height: piece.size,
            };
            let rect = if sliced {
                FragmentRect {
                    y: insets.top + placed.start + piece.origin,
                    height: whole,
                    ..shown
                }
            } else {
                shown
            };
            extend(&mut reach, shown);
            // A box in a wrapper hangs from the wrapper's fragment in its
            // column, from where that fragment stands.
            let (parent, shift) = item
                .wrapper
                .and_then(|wrapper| {
                    wrapper_fragments
                        .iter()
                        .find(|(key, _, _)| *key == (wrapper, placed.row, piece.column))
                })
                .map_or((container, (0.0, 0.0)), |&(_, record, rect)| {
                    (record, (rect.x, rect.y))
                });
            let clip = (own.len() > 1).then(|| {
                let column_x = left_of(placed);
                // A piece the box goes on after ends where it does, which
                // may be short of the column end; the last one shows what
                // overflows the box too.
                let block = if order_in_item + 1 < own.len() {
                    piece.top + piece.size
                } else {
                    rows[placed.row].length.max(piece.top + piece.size)
                };
                FragmentRect {
                    x: column_x.min(x) - shift.0,
                    y: insets.top + placed.start - shift.1,
                    width: (x + item.size.width).max(column_x + room) - column_x.min(x),
                    height: block,
                }
                .into()
            });
            let fragment = LayoutFragment {
                node_id: item.child,
                parent: Some(parent),
                fragmentainer: rows[placed.row].first_column + piece.column,
                rect: FragmentRect {
                    x: rect.x - shift.0,
                    y: rect.y - shift.1,
                    ..rect
                },
                fragmentainer_clip: clip,
                fragment_index: order_in_item,
                fragment_count: own.len(),
                line_start: piece.lines.map(|(start, _)| start),
                line_end: piece.lines.map(|(_, end)| end),
            };
            tree.fragment_tree.try_push(fragment)?;
            // Each piece paints the whole box placed at its column, where
            // its lines already are: the range only names the column.
            if let Some((line_start, line_end)) = piece.lines {
                text_fragments.push(MulticolTextFragment {
                    line_start,
                    line_end,
                    fragmentainer: rows[placed.row].first_column + piece.column,
                    x: 0.0,
                    y: 0.0,
                });
            }
        }
        if !text_fragments.is_empty()
            && let Some(root) = tree.nodes[item.child].ifc.as_mut()
        {
            root.multicol_fragments = Some(text_fragments);
            root.multicol_fragment_origins_recorded = true;
            root.multicol_fragment_physical_offsets = true;
        }
    }
    // Rules go in the gaps between two columns of a row that both hold
    // content (CSS Multi-column 1 §4.3), across the row's block size.
    let mut gaps = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let occupied: std::collections::BTreeSet<usize> = arrangement
            .placed
            .iter()
            .filter(|placed| {
                placed.row == row_index
                    && placed.piece.size > 0.0
                    && !items[placed.piece.item].spanner
            })
            .map(|placed| placed.piece.column)
            .collect();
        for &column in &occupied {
            if occupied.contains(&(column + 1)) {
                let middle = if context.rtl {
                    -context.column_gap / 2.0
                } else {
                    column_width + context.column_gap / 2.0
                };
                gaps.push((
                    column_left(column) + middle,
                    insets.top + row.start,
                    row.length,
                ));
            }
        }
    }
    tree.nodes[index].row_column_gaps = Some(gaps);
    // How far the columns reach, past the container where they overflow it.
    Some(reach)
}

/// Whether a box has border or padding on either end of the block axis,
/// which its pieces slice.
fn has_block_edge_insets(layout: &BoxLayout) -> bool {
    layout.border.top + layout.padding.top > 0.0
        || layout.border.bottom + layout.padding.bottom > 0.0
}
