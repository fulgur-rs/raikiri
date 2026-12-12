//! Columns of a multicol container in a vertical writing mode.
//!
//! In `vertical-rl` and `vertical-lr` the inline axis of a multicol container
//! is its physical height, so its columns divide that height: each column is
//! as wide as the content box along the physical x axis, which is the block
//! axis, and the columns follow each other down the page (CSS Multi-column 1
//! §2, CSS Writing Modes 4 §2.1). The other column strategies place
//! horizontal columns side by side and stack their content down the
//! physical y axis.
//!
//! This one lays the children of a vertical container out at the inline size
//! of a column, stacks them along the block axis (to the right in
//! `vertical-lr`, to the left in `vertical-rl`), and breaks that stream into
//! columns: a box with nothing rendered inside it is sliced at a column end,
//! and a paragraph breaks between its lines, as `orphans` and `widows` allow
//! (CSS Fragmentation 3 §4.4). A spanner (`column-span: all`) ends a row of
//! columns and the content after it starts the next. Columns of an auto
//! block size, or that `column-fill: balance` fills, take the least block
//! size at which the stream fits the column count. A container whose content
//! is its own lines breaks them the same way.
//!
//! A box that only holds blocks and adds nothing of its own puts them in the
//! stream in its place, and a float at the end of the content takes its
//! place in the stream like a block, at the line-left or line-right edge of
//! its column. Containers with other content (floats before other content,
//! out-of-flow boxes, nested column containers, other wrappers, atomic
//! inlines) keep the ordinary block layout.

use super::*;
use crate::fragment::{FragmentRect, LayoutFragment};
use crate::layout::ifc::projection::REPLACED_BOX_TAGS;
use crate::layout::protocol::OverflowOrigin;
use crate::node::{MulticolTextFragment, NodeData};
use raikiri_layout_style::values::{ExpandedDimension, ExpandedLengthPercentageAuto};
use raikiri_style::property::{BreakBetween, BreakInside, DisplayValue, WritingMode};

#[cfg(test)]
mod tests;

/// A tolerance for comparing block offsets summed from layout units.
const EPSILON: f32 = 0.01;

/// The most columns a box without lines is sliced into.
const MAX_COLUMNS: usize = 1_024;

/// How many times the balancing search halves its interval.
const BALANCE_STEPS: usize = 32;

/// A child of the container in the stream of the columns.
struct Item {
    child: usize,
    /// The physical border box size the child was laid out at.
    size: Size<f32>,
    /// The resolved physical margins of the child.
    margin: Edges<f32>,
    /// The block-start and block-end margins.
    block_margins: (f32, f32),
    /// Whether a forced column break comes before the child.
    break_before: bool,
    /// Whether a forced column break comes after the child.
    break_after: bool,
    /// Whether the child avoids a column break inside it (`break-inside`).
    avoid_inside: bool,
    /// The block extents of the lines of a paragraph, measured from the
    /// block-start edge of its border box. `None` for a box with nothing
    /// rendered inside it.
    lines: Option<Vec<(f32, f32)>>,
    /// The block-end padding and border of a paragraph, which a column
    /// break never splits.
    end_edge: f32,
    orphans: usize,
    widows: usize,
    /// Whether the child spans all the columns (`column-span: all`).
    spanner: bool,
    /// For a float, whether it floats to the line-right side of its column.
    float: Option<bool>,
    /// The plain wrapper that holds the child, if any.
    wrapper: Option<usize>,
}

impl Item {
    /// The block size of the border box.
    fn block_size(&self) -> f32 {
        self.size.width
    }

    /// What a paragraph whose last line ends at `last` takes after that
    /// line: the block space its content leaves unused, which a column end
    /// slices, and its block-end padding and border, which it does not.
    fn tail(&self, last: f32) -> (f32, f32) {
        let after = (self.block_size() - last).max(0.0);
        let edge = self.end_edge.min(after);
        (after - edge, edge)
    }
}

/// The part of an item that one column holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    item: usize,
    column: usize,
    /// Where the piece starts, along the block axis from the start of the
    /// column.
    top: f32,
    /// The block size of the piece.
    size: f32,
    /// Where the block-start edge of the whole item would lie in the column:
    /// above the piece by what the pieces before it took.
    origin: f32,
    /// The lines of a paragraph that the piece holds.
    lines: Option<(usize, usize)>,
    /// The row of columns the piece is in: the run of children between
    /// spanners that it belongs to.
    row: usize,
}

/// The pieces the stream of `items` breaks into, in columns `height` long
/// along the block axis, with the block offset at which the content of the
/// last column ends.
fn place(items: &[Item], height: f32) -> (Vec<Piece>, f32) {
    let mut pieces = Vec::new();
    let mut column = 0usize;
    // How much of the current column the content before took.
    let mut used = 0.0f32;
    let mut previous_end_margin = None;
    for (index, item) in items.iter().enumerate() {
        let (start_margin, end_margin) = item.block_margins;
        let after_forced = index > 0 && (item.break_before || items[index - 1].break_after);
        // A forced break after the child before takes this boundary already.
        if item.break_before && index > 0 && !items[index - 1].break_after {
            column += 1;
            used = 0.0;
            // Margins on either side of a break do not collapse together.
            previous_end_margin = None;
        }
        let margin = match previous_end_margin {
            // The margins of a float do not collapse (CSS 2, 8.3.1).
            Some(previous) if item.float.is_some() => previous + start_margin,
            Some(previous) => collapse(previous, start_margin),
            None => start_margin,
        };
        // A margin that an unforced column break precedes is truncated (CSS
        // Fragmentation 3 §5.2), except at the start of the first column; one
        // after a forced break is kept.
        if used > 0.0 || column == 0 || after_forced {
            used += margin;
        }
        // Whether content before the item stands in its column: only then is
        // there a break opportunity before it (CSS Fragmentation 3 §4.1).
        let mut follows_content = pieces
            .last()
            .is_some_and(|piece: &Piece| piece.column == column);
        // A box that avoids a break inside it starts the next column rather
        // than break, unless it starts a column already.
        if used > 0.0
            && item.block_size() > 0.0
            && (used >= height - EPSILON
                || follows_content
                    && item.avoid_inside
                    && used + item.block_size() > height + EPSILON)
        {
            column += 1;
            used = 0.0;
            follows_content = false;
        }
        match item.lines.as_deref() {
            // A box without lines is sliced where a column ends.
            None | Some([]) => {
                let whole = item.block_size();
                let mut taken = 0.0f32;
                loop {
                    let room = (height - used).max(0.0);
                    // The last column there may be takes the rest, which
                    // bounds the pieces of a box however long it is.
                    let take = if room <= EPSILON && used <= 0.0 || column + 1 >= MAX_COLUMNS {
                        whole - taken
                    } else {
                        (whole - taken).min(room)
                    };
                    pieces.push(Piece {
                        item: index,
                        column,
                        top: used,
                        size: take,
                        origin: used - taken,
                        lines: None,
                        row: 0,
                    });
                    taken += take;
                    used += take;
                    if whole - taken > EPSILON {
                        column += 1;
                        used = 0.0;
                    } else {
                        break;
                    }
                }
            }
            Some(extents) => {
                let count = extents.len();
                let (spare, edge) = item.tail(extents[count - 1].1);
                // The block-end padding and border go with the last line,
                // unless block space the content leaves unused lies between
                // them, as in Chromium.
                let trailing = if spare > EPSILON { 0.0 } else { edge };
                let mut start = 0usize;
                // Where in the item the pieces of its lines end.
                let offset = loop {
                    // The block offset, within the item, where the piece
                    // starts: its border edge for the first piece, the first
                    // line of the piece after that.
                    let from = if start == 0 { 0.0 } else { extents[start].0 };
                    let room = height - used;
                    let fitting = start
                        + extents[start..]
                            .iter()
                            .enumerate()
                            .take_while(|(offset, extent)| {
                                let tail = if start + offset + 1 == count {
                                    trailing
                                } else {
                                    0.0
                                };
                                extent.1 + tail - from <= room + EPSILON
                            })
                            .count();
                    // Too few lines for `orphans` move the paragraph to the
                    // next column, past the content before it.
                    let orphans = item.orphans.min(count);
                    if start == 0 && follows_content && fitting < orphans {
                        column += 1;
                        used = 0.0;
                        follows_content = false;
                        continue;
                    }
                    let widows = item.widows.clamp(1, count);
                    let widows =
                        if extents[count - 1].1 - extents[count - widows].0 <= height + EPSILON {
                            widows
                        } else {
                            1
                        };
                    let end = piece_end(start, fitting, count, (item.orphans, widows))
                        .max(start + 1)
                        .min(count);
                    // Block-end edges that do not fit with the last line, where
                    // no break between lines makes room for them, go to the
                    // next column on their own.
                    let end_offset = if end == count && fitting == count {
                        extents[end - 1].1 + trailing
                    } else {
                        extents[end - 1].1
                    };
                    // A piece that a column end follows takes the rest of
                    // the column, as in Chromium.
                    let size = if end < count {
                        (end_offset - from).max(height - used)
                    } else {
                        end_offset - from
                    };
                    pieces.push(Piece {
                        item: index,
                        column,
                        top: used,
                        size,
                        origin: used - from,
                        lines: Some((start, end)),
                        row: 0,
                    });
                    used += end_offset - from;
                    start = end;
                    if start < count {
                        column += 1;
                        used = 0.0;
                    } else {
                        break end_offset;
                    }
                };
                place_tail(
                    &mut pieces,
                    (index, count),
                    (offset, item.block_size()),
                    item.block_size() - edge,
                    (&mut column, &mut used),
                    height,
                );
            }
        }
        previous_end_margin = Some(end_margin);
        if item.break_after && index + 1 < items.len() {
            column += 1;
            used = 0.0;
            previous_end_margin = None;
        }
    }
    let end = used + previous_end_margin.unwrap_or(0.0).max(0.0);
    (pieces, end)
}

/// Place what remains of a paragraph, item `index` of `count` lines, after
/// its lines: from `offset` within it to its block-end edge `end`, where the
/// block-end padding and border, from `edge_start` on, break no more. The
/// unused block space before them is sliced where a column ends; the first
/// part goes on in the column of the last line.
fn place_tail(
    pieces: &mut Vec<Piece>,
    (index, count): (usize, usize),
    (mut offset, end): (f32, f32),
    edge_start: f32,
    (column, used): (&mut usize, &mut f32),
    height: f32,
) {
    while end - offset > EPSILON {
        let room = (height - *used).max(0.0);
        let fresh = *used <= 0.0;
        let take = if end - offset <= room + EPSILON
            || fresh && room <= EPSILON
            || *column + 1 >= MAX_COLUMNS
        {
            end - offset
        } else if edge_start - offset > EPSILON {
            (edge_start - offset).min(room)
        } else if fresh {
            // The edges overflow a column of their own.
            end - offset
        } else {
            *column += 1;
            *used = 0.0;
            continue;
        };
        match pieces.last_mut() {
            Some(piece) if piece.item == index && piece.column == *column => piece.size += take,
            _ => pieces.push(Piece {
                item: index,
                column: *column,
                top: *used,
                size: take,
                origin: *used - offset,
                lines: Some((count, count)),
                row: 0,
            }),
        }
        offset += take;
        *used += take;
        if end - offset > EPSILON {
            *column += 1;
            *used = 0.0;
        }
    }
}

/// A row of columns, or a spanner, along the block axis of the container.
struct Row {
    /// Where the row starts, along the block axis from the content box edge.
    start: f32,
    /// The block size of the row.
    block: f32,
    /// The number of the first column of the row among those of the
    /// container.
    first_column: usize,
}

/// The pieces of `items` in rows of `count` columns that the spanners among
/// them separate, with the rows and the block offset where the last one
/// ends. The rows before a spanner balance their columns (CSS Multi-column 1
/// §8.1); so does the last one, unless `fills` is set: then it fills the
/// room `block_size` leaves it, or, with no block size, it is one column as
/// long as its content, as in Chromium.
fn place_rows(
    items: &[Item],
    count: usize,
    block_size: Option<f32>,
    fills: bool,
) -> (Vec<Piece>, Vec<Row>, f32) {
    let mut pieces = Vec::new();
    let mut rows = Vec::new();
    let mut start = 0.0f32;
    let mut first_column = 0usize;
    let mut index = 0usize;
    // The block-end margin of the spanner just placed.
    let mut spanner_end_margin = None;
    while index < items.len() {
        let item = &items[index];
        if item.spanner {
            let (mut before, after) = item.block_margins;
            // The margins of adjoining spanners collapse.
            if let Some(previous) = spanner_end_margin {
                start -= previous;
                before = collapse(previous, before);
            }
            spanner_end_margin = Some(after);
            pieces.push(Piece {
                item: index,
                column: 0,
                top: before,
                size: item.block_size(),
                origin: before,
                lines: None,
                row: rows.len(),
            });
            let block = before + item.block_size() + after;
            rows.push(Row {
                start,
                block,
                first_column,
            });
            first_column += 1;
            start += block;
            index += 1;
            continue;
        }
        spanner_end_margin = None;
        let end = index
            + items[index..]
                .iter()
                .position(|item| item.spanner)
                .unwrap_or(items.len() - index);
        let row = &items[index..end];
        let room = block_size.map(|size| (size - start).max(0.0));
        let block = match room {
            Some(room) if fills && end == items.len() => room,
            // Unbroken but for forced breaks, the content sets the length
            // of its longest column.
            None if fills && end == items.len() => {
                unbroken_column_ends(row).into_iter().fold(0.0, f32::max)
            }
            // Content that the room cannot hold overflows the columns, which
            // keep to the room.
            _ => balanced_height(row, count, room).min(room.unwrap_or(f32::INFINITY)),
        };
        let (placed, _) = place(row, block);
        let columns = columns_taken(&placed);
        pieces.extend(placed.into_iter().map(|piece| Piece {
            item: piece.item + index,
            row: rows.len(),
            ..piece
        }));
        rows.push(Row {
            start,
            block,
            first_column,
        });
        first_column += columns;
        start += block;
        index = end;
    }
    (pieces, rows, start)
}

/// Two adjoining margins collapsed into one (CSS 2, 8.3.1).
fn collapse(a: f32, b: f32) -> f32 {
    a.max(0.0).max(b.max(0.0)) + a.min(0.0).min(b.min(0.0))
}

/// How many columns `pieces` take.
fn columns_taken(pieces: &[Piece]) -> usize {
    pieces.last().map_or(1, |piece| piece.column + 1)
}

/// How far the content of each column runs when only forced breaks divide
/// the stream.
fn unbroken_column_ends(items: &[Item]) -> Vec<f32> {
    let (unbroken, end) = place(items, f32::INFINITY);
    let mut column_ends = vec![0.0f32; columns_taken(&unbroken)];
    for piece in &unbroken {
        column_ends[piece.column] = column_ends[piece.column].max(piece.top + piece.size);
    }
    if let Some(last) = column_ends.last_mut() {
        *last = last.max(end);
    }
    column_ends
}

/// The least column block size, up to `limit`, at which the stream of
/// `items` fits `count` columns.
fn balanced_height(items: &[Item], count: usize, limit: Option<f32>) -> f32 {
    // A line never breaks, and the columns are first made long enough to
    // hold the orphans and the widows of each paragraph, as in Chromium.
    // The first piece of a paragraph holds its block-start edges, and the
    // first item of the stream its block-start margin too; the last piece
    // holds the block-end edges.
    let floor = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let lines = item.lines.as_ref().filter(|lines| !lines.is_empty())?;
            let count = lines.len();
            let orphans = item.orphans.clamp(1, count);
            let widows = item.widows.clamp(1, count);
            let tallest = lines
                .iter()
                .map(|(start, end)| end - start)
                .fold(0.0f32, f32::max);
            let margin = if index == 0 {
                item.block_margins.0
            } else {
                0.0
            };
            let (spare, edge) = item.tail(lines[count - 1].1);
            let trailing = if spare > EPSILON { 0.0 } else { edge };
            Some(
                tallest
                    .max(margin + lines[orphans - 1].1)
                    .max(lines[count - 1].1 + trailing - lines[count - widows].0),
            )
        })
        // A box that avoids a break inside it is first given a column of its
        // own length.
        .chain(
            items
                .iter()
                .filter(|item| item.avoid_inside)
                .map(Item::block_size),
        )
        .fold(0.0f32, f32::max);
    // The stream in one column, which the columns share as evenly as
    // breaks allow.
    // Forced breaks split it into columns already: the content of each
    // counts.
    let total: f32 = unbroken_column_ends(items).iter().sum();
    let mut high = limit.map_or(total, |limit| limit.min(total)).max(floor);
    if columns_taken(&place(items, high).0) > count {
        return limit.unwrap_or(high).max(high);
    }
    let mut low = floor.max(total / count as f32).min(high);
    if columns_taken(&place(items, low).0) <= count {
        return low;
    }
    for _ in 0..BALANCE_STEPS {
        if high - low <= 1.0 / 64.0 {
            break;
        }
        let middle = (low + high) / 2.0;
        if columns_taken(&place(items, middle).0) <= count {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Whether `index` is a vertical multicol container that this strategy lays
/// out, with the children it places.
pub(super) fn supported(tree: &LayoutSession<'_>, index: usize) -> Option<Vec<usize>> {
    if !tree.nodes[index].used_writing_mode.is_vertical()
        || !tree.context.fragmentation_stack.is_empty()
        || multicol_has_out_of_flow_descendant(tree, index)
        || multicol_has_nested_descendant(tree, index)
        // A preferred aspect ratio sizes the container by a rule this
        // strategy does not apply.
        || style_of(tree, index).aspect_ratio().is_some()
    {
        return None;
    }
    // A container whose content is its own lines places them as one
    // paragraph, which stands for the container among its children.
    if layout_node(tree, index).ifc.is_some() {
        // Lines that run up the page are placed from the far end of the
        // container's whole height, not of their column, so they keep the
        // ordinary layout.
        let reversed = tree.nodes[index].multicol.is_some_and(|style| {
            style.rtl != (tree.nodes[index].used_writing_mode == WritingMode::SidewaysLr)
        });
        return (!reversed && has_rendered_children(tree, index) && holds_only_text(tree, index))
            .then(|| vec![index]);
    }
    let mut placed = Vec::new();
    // Content after a float flows beside it, which this strategy does not
    // do: a float stands only at the end of the content.
    let mut floated = false;
    for child in flow_children(tree, index) {
        place_child(tree, index, child, true, (&mut placed, &mut floated))?;
    }
    (!placed.is_empty()).then_some(placed)
}

/// Add `child` of the container `index`, or of a wrapper in it, to the boxes
/// `placed` in the stream of the columns, or the boxes a wrapper holds in its
/// place, where `wrappers` allows one; `None` when the strategy does not
/// take the child. `floated` records a float, after which nothing may come.
fn place_child(
    tree: &LayoutSession<'_>,
    index: usize,
    child: usize,
    wrappers: bool,
    (placed, floated): (&mut Vec<usize>, &mut bool),
) -> Option<()> {
    let node = layout_node(tree, child);
    if !node.is_in_document() || node.is_display_none() {
        return Some(());
    }
    match &node.data {
        NodeData::Text(text) if text.text_content.trim().is_empty() => return Some(()),
        data => matches!(data, NodeData::Element(_)).then_some(())?,
    }
    let style = style_of(tree, child);
    let float = style.float().is_floated();
    if *floated
        // A spanner in a wrapper splits the wrapper between rows.
        || !wrappers && spanning::is_spanner(tree, child)
        || node.display() != DisplayValue::Block
        // A float of an automatic inline size shrinks to fit its content,
        // which the layout of the child here does not do.
        || float && style.size().height == Dimension::auto()
        || node.layout_position() != Position::Static
        || style.overflow().x != Overflow::Visible
        || style.overflow().y != Overflow::Visible
        || node.has_before_or_after_content
        || node.used_writing_mode != tree.nodes[index].used_writing_mode
        || node.multicol.is_some()
        // Cloned decorations repeat at each column edge, which a box
        // placed whole at each column does not draw.
        || node.clones_box_decorations
        // Breaks avoided between siblings move them as a group, which
        // this strategy does not do.
        || [node.break_before, node.break_after]
            .iter()
            .any(|value| matches!(value, BreakBetween::Avoid | BreakBetween::AvoidColumn))
        || node
            .tag_name()
            .is_some_and(|tag| REPLACED_BOX_TAGS.contains(&tag))
        || !wrappers && leans_on_its_wrapper(&style)
    {
        return None;
    }
    if has_rendered_children(tree, child) && !holds_only_text(tree, child) {
        // A box that holds only blocks and takes no room of its own puts
        // them in the stream in its place.
        (wrappers && is_plain_wrapper(tree, index, child)).then_some(())?;
        let before = placed.len();
        for nested in flow_children(tree, child) {
            // A box the wrapper holds through `display: contents` would not
            // find the wrapper as its parent.
            (tree.nodes[nested].parent == Some(child)).then_some(())?;
            place_child(tree, index, nested, false, (&mut *placed, &mut *floated))?;
        }
        return (placed.len() > before).then_some(());
    }
    *floated = float;
    placed.push(child);
    Some(())
}

/// Whether a block that a plain wrapper holds needs the wrapper itself: a
/// percentage of the wrapper's block size, which is automatic and so makes
/// the percentage behave as `auto`, or a negative block margin, which pulls
/// the block back over the ones before it so that they overflow the wrapper.
/// Laid out against the container, with the wrapper spanning its blocks, the
/// block would reproduce neither.
fn leans_on_its_wrapper(style: &LayoutStyleView<'_>) -> bool {
    let (size, min, max, margin) = (
        style.size(),
        style.min_size(),
        style.max_size(),
        style.margin(),
    );
    matches!(
        size.width.expand(),
        ExpandedDimension::Percent(_)
            | ExpandedDimension::Calc(_)
            | ExpandedDimension::FitContentPercent(_)
            | ExpandedDimension::FitContentCalc(_)
    ) || [min.width, max.width].iter().any(|value| {
        matches!(
            value.expand(),
            ExpandedLengthPercentageAuto::Percent(_) | ExpandedLengthPercentageAuto::Calc(_)
        )
    }) || [margin.left, margin.right]
        .iter()
        .any(|margin| match margin.expand() {
            ExpandedLengthPercentageAuto::Length(value)
            | ExpandedLengthPercentageAuto::Percent(value) => value < 0.0,
            // The sign of a `calc()` may change with its basis.
            other => matches!(other, ExpandedLengthPercentageAuto::Calc(_)),
        })
}

/// Whether `id`, a block in the container `index` that holds blocks, adds
/// nothing to them: no margin, border or padding, no size of its own, no
/// break before, after or inside it, no formatting context or containment of
/// its own, no aspect ratio, the direction of the container, and it neither
/// floats nor spans the columns. Its blocks then take its place in the stream
/// of the columns.
fn is_plain_wrapper(tree: &LayoutSession<'_>, index: usize, id: usize) -> bool {
    let node = layout_node(tree, id);
    let style = style_of(tree, id);
    let (margin, padding, border) = (style.margin(), style.padding(), style.border());
    let margins = [margin.left, margin.right, margin.top, margin.bottom];
    let insets = [
        padding.left,
        padding.right,
        padding.top,
        padding.bottom,
        border.left,
        border.right,
        border.top,
        border.bottom,
    ];
    let (size, min, max) = (style.size(), style.min_size(), style.max_size());
    !style.float().is_floated()
        && !spanning::is_spanner(tree, id)
        && !node.roots_block_context()
        && !node.paints_whole_box_effects
        && style.contain() == Contain::NONE
        // A preferred aspect ratio gives the wrapper a block size of its own.
        && style.aspect_ratio().is_none()
        && style.direction() == style_of(tree, index).direction()
        && node.break_before == BreakBetween::Auto
        && node.break_after == BreakBetween::Auto
        && node.break_inside == BreakInside::Auto
        // Only a length or a percentage of zero is zero at every basis; a
        // `calc()` may be zero at some and not at others.
        && margins.iter().all(|margin| {
            matches!(
                margin.expand(),
                ExpandedLengthPercentageAuto::Length(0.0) | ExpandedLengthPercentageAuto::Percent(0.0)
            )
        })
        && insets.iter().all(|inset| {
            matches!(
                inset.expand(),
                ExpandedLengthPercentage::Length(0.0) | ExpandedLengthPercentage::Percent(0.0)
            )
        })
        && [size.width, size.height]
            .iter()
            .all(|value| *value == Dimension::auto())
        && [min.width, min.height, max.width, max.height]
            .iter()
            .all(|value| value.is_auto())
}

/// The plain wrapper of `child` in the container `index`, whose blocks take
/// its place in the stream (see [`is_plain_wrapper`]).
fn wrapper_of(tree: &LayoutSession<'_>, index: usize, child: usize) -> Option<usize> {
    tree.nodes[child].parent.filter(|&parent| {
        parent != index && layout_node(tree, parent).display() == DisplayValue::Block
    })
}

/// Whether `id` has a child that renders: an element or text that is not
/// collapsible white space.
fn has_rendered_children(tree: &LayoutSession<'_>, id: usize) -> bool {
    layout_node(tree, id).children.iter().any(|&child| {
        let node = layout_node(tree, child);
        node.is_in_document()
            && !node.is_display_none()
            && match &node.data {
                NodeData::Text(text) => !text.text_content.trim().is_empty(),
                _ => true,
            }
    })
}

/// Whether what `id` holds is text in inline boxes and nothing else, which
/// makes lines the columns may break between.
fn holds_only_text(tree: &LayoutSession<'_>, id: usize) -> bool {
    let mut pending = layout_node(tree, id).children.clone();
    let mut seen = 0usize;
    while let Some(child) = pending.pop() {
        seen += 1;
        if seen > MAX_WHOLE_BOX_DESCENDANTS {
            return false;
        }
        let node = layout_node(tree, child);
        if !node.is_in_document() || node.is_display_none() {
            continue;
        }
        match node.kind() {
            NodeKind::Text => {}
            NodeKind::Element
                if node.display() == DisplayValue::Inline
                    && node.layout_position() == Position::Static
                    && !node.has_before_or_after_content
                    && !style_of(tree, child).float().is_floated()
                    && !node
                        .tag_name()
                        .is_some_and(|tag| REPLACED_BOX_TAGS.contains(&tag)) =>
            {
                pending.extend(node.children.iter().copied());
            }
            _ => return false,
        }
    }
    true
}

/// The physical extents of the content box of the container: its block-start
/// and inline-start offsets from the border box, and the insets on each side.
fn container_insets(tree: &LayoutSession<'_>, index: usize, basis: f32) -> Edges<f32> {
    let style = style_of(tree, index);
    let (padding, border) = (style.padding(), style.border());
    let side = |padding: LengthPercentage, border: LengthPercentage| {
        multicol_resolve_inset(tree, padding, basis) + multicol_resolve_inset(tree, border, basis)
    };
    Edges {
        left: side(padding.left, border.left),
        right: side(padding.right, border.right),
        top: side(padding.top, border.top),
        bottom: side(padding.bottom, border.bottom),
    }
}

/// Lay out the vertical multicol container `node_id` with its `children` (see
/// [`supported`]), or `None` where its content turns out to be beyond this
/// strategy, which leaves the container to the ordinary block layout.
pub(super) fn layout(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    style: MulticolStyle,
    children: &[usize],
) -> Option<LayoutOutput> {
    let index = usize::from(node_id);
    let writing_mode = tree.nodes[index].used_writing_mode;
    let right_to_left = matches!(
        writing_mode,
        WritingMode::VerticalRl | WritingMode::SidewaysRl
    );
    // The inline axis runs up the page in `sideways-lr`, so its columns
    // follow each other upward unless `direction` reverses them as well.
    let style = MulticolStyle {
        rtl: style.rtl != (writing_mode == WritingMode::SidewaysLr),
        ..style
    };
    let css = style_of(tree, index);
    let parent_width = inputs.parent_size.width;
    // Percentages of the insets resolve against the inline size of the
    // containing block, its physical height when it is vertical.
    let basis = crate::layout::dispatch::ifc_parent_inline_size(tree, index, inputs.parent_size)
        .unwrap_or(0.0)
        .max(0.0);
    let insets = container_insets(tree, index, basis);
    let border_box = css.box_sizing() == TaffyBoxSizing::BorderBox;
    let content = |size: Option<f32>, edges: f32| {
        size.map(|size| {
            if border_box {
                (size - edges).max(0.0)
            } else {
                size
            }
        })
    };
    let vertical_edges = insets.top + insets.bottom;
    let horizontal_edges = insets.left + insets.right;
    // The inline size of the container: its physical height.
    let authored_height =
        multicol_definite_dimension(tree, css.size().height, inputs.parent_size.height);
    // The content-box size limits `min` and `max`, resolved against `basis`.
    let limits =
        |min: LengthPercentageAuto, max: LengthPercentageAuto, basis: Option<f32>, edges: f32| {
            (
                content(min.maybe_resolve(basis), edges).unwrap_or(0.0),
                content(max.maybe_resolve(basis), edges).unwrap_or(f32::INFINITY),
            )
        };
    let (min_inline, max_inline) = limits(
        css.min_size().height,
        css.max_size().height,
        inputs.parent_size.height,
        vertical_edges,
    );
    let (min_block, max_block) = limits(
        css.min_size().width,
        css.max_size().width,
        parent_width,
        horizontal_edges,
    );
    let inline_size = match inputs.known_dimensions.height {
        Some(height) => (height - vertical_edges).max(0.0),
        None => content(authored_height, vertical_edges)?
            .min(max_inline)
            .max(min_inline),
    };
    // The block size, when it does not follow the content: its physical width.
    let authored_width = multicol_definite_dimension(tree, css.size().width, parent_width);
    let block_size = match inputs.known_dimensions.width {
        Some(width)
            if authored_width.is_some() || inputs.sizing_mode == SizingMode::ContentSize =>
        {
            Some((width - horizontal_edges).max(0.0))
        }
        _ => content(authored_width, horizontal_edges)
            .map(|width| width.min(max_block).max(min_block)),
    };
    let context = FragmentationContext::resolve(inline_size, block_size, style)?;
    let column_inline = context.column_width;
    let perform = inputs.run_mode == RunMode::PerformLayout;
    // A measure lays the paragraphs out again, which forgets where the last
    // layout placed their lines in the columns; the measure puts that back.
    let placements: Vec<_> = if perform {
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

    let mut items = Vec::with_capacity(children.len());
    for &child in children {
        if child == index {
            let own = own_paragraph(tree, node_id, inputs, column_inline, vertical_edges)?;
            items.push(own);
            continue;
        }
        let spanner = spanning::is_spanner(tree, child);
        // A spanner is as long as the container along the inline axis.
        let room = if spanner { inline_size } else { column_inline };
        let float = match style_of(tree, child).float() {
            Float::Left => Some(false),
            Float::Right => Some(true),
            Float::None => None,
        };
        let (mut margin, auto_height, (lead, end_edge), auto_margins) = {
            let child_style = style_of(tree, child);
            let margin = child_style.margin();
            let (padding, border) = (child_style.padding(), child_style.border());
            // The child's own layout resolves percentages of its padding
            // against another basis than the column; such a child falls back.
            let edges = [padding.left, padding.right, padding.top, padding.bottom];
            // A `calc()` may hold a percentage that two probes miss, as
            // negative padding clamps to zero.
            if edges
                .iter()
                .any(|edge| !matches!(edge.expand(), ExpandedLengthPercentage::Length(_)))
            {
                return None;
            }
            let left =
                padding.left.resolve_or_zero(Some(room)) + border.left.resolve_or_zero(Some(room));
            let right = padding.right.resolve_or_zero(Some(room))
                + border.right.resolve_or_zero(Some(room));
            let edges = if right_to_left {
                (right, left)
            } else {
                (left, right)
            };
            // Margins resolve against the inline size of the containing
            // block, the column (CSS Writing Modes 4 §7.2).
            let resolve =
                |value: LengthPercentageAuto| value.maybe_resolve(Some(room)).unwrap_or(0.0);
            (
                Edges {
                    left: resolve(margin.left),
                    right: resolve(margin.right),
                    top: resolve(margin.top),
                    bottom: resolve(margin.bottom),
                },
                child_style.size().height == Dimension::auto(),
                edges,
                // The auto margins of a float are zero (CSS 2, 10.3.5).
                (
                    float.is_none() && margin.top.is_auto(),
                    float.is_none() && margin.bottom.is_auto(),
                ),
            )
        };
        tree.nodes[child].cache.clear();
        // The lines of a paragraph decide where the columns break it, so a
        // measure of the container lays the children out as well.
        let input = LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size {
                width: None,
                height: auto_height.then(|| (room - margin.top - margin.bottom).max(0.0)),
            },
            known_dimensions_are_definite: Size {
                width: false,
                height: true,
            },
            parent_size: Size {
                width: block_size,
                height: Some(room),
            },
            available_space: Size {
                width: AvailableSpace::MaxContent,
                height: AvailableSpace::Definite(room),
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let output = tree.compute_child_layout(NodeId::from(child), input);
        // Auto margins along the inline axis share the room the child leaves
        // in its column, none when it overflows (CSS 2, 10.3.3).
        let free = (room - output.size.height - margin.top - margin.bottom).max(0.0);
        match auto_margins {
            (true, true) => (margin.top, margin.bottom) = (free / 2.0, free / 2.0),
            (true, false) => margin.top = free,
            (false, true) => margin.bottom = free,
            (false, false) => {}
        }
        let lines = if has_rendered_children(tree, child) {
            let node = layout_node(tree, child);
            let root = node.ifc.as_ref()?;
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
        if lines.is_none()
            && output.size.width <= 0.0
            && (margin.left != 0.0 || margin.right != 0.0)
        {
            return None;
        }
        let node = layout_node(tree, child);
        items.push(Item {
            child,
            size: output.size,
            margin,
            block_margins: if right_to_left {
                (margin.right, margin.left)
            } else {
                (margin.left, margin.right)
            },
            break_before: node.break_before == BreakBetween::Column,
            break_after: node.break_after == BreakBetween::Column,
            avoid_inside: matches!(
                node.break_inside,
                BreakInside::Avoid | BreakInside::AvoidColumn
            ),
            lines,
            end_edge,
            orphans: node.paragraph_orphans.max(1),
            widows: node.paragraph_widows.max(1),
            spanner,
            float,
            wrapper: wrapper_of(tree, index, child),
        });
    }

    let fills = style.column_fill == ColumnFillValue::Auto;
    let (mut pieces, mut rows, mut content_end) =
        place_rows(&items, context.column_count, block_size, fills);
    // Content that would make the container longer than its maximum block
    // size breaks into columns that keep to it, overflowing into more
    // columns; a minimum block size only lengthens the box.
    let mut block_size = block_size;
    if block_size.is_none() && content_end > max_block {
        block_size = Some(max_block);
        (pieces, rows, content_end) = place_rows(&items, context.column_count, block_size, fills);
    }
    let content_block = block_size.unwrap_or_else(|| content_end.max(min_block));
    let size = Size {
        width: content_block + horizontal_edges,
        height: inputs
            .known_dimensions
            .height
            .unwrap_or(inline_size + vertical_edges),
    };
    let mut output = LayoutOutput::from_outer_size(size);
    if !perform {
        for (child, fragments, recorded, physical, extents, baseline) in placements {
            if let Some(root) = tree.nodes[child].ifc.as_mut() {
                root.multicol_fragments = fragments;
                root.multicol_fragment_origins_recorded = recorded;
                root.multicol_fragment_physical_offsets = physical;
                root.multicol_piece_extents = extents;
                root.columns_last_baseline = baseline;
            }
        }
        return Some(output);
    }

    // The physical left edge of a block range of the content box.
    let block_left = |top: f32, length: f32| {
        if right_to_left {
            insets.left + content_block - top - length
        } else {
            insets.left + top
        }
    };
    let column_top = |column: usize| insets.top + context.column_offset_x(column);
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
    for piece in &pieces {
        let Some(wrapper) = items[piece.item].wrapper else {
            continue;
        };
        // A float, with its margins, adds nothing to the block size of its
        // wrapper: in a column of its own, the wrapper only starts there.
        let float = items[piece.item].float.is_some();
        let (start, end) = if float {
            (rows[piece.row].start, rows[piece.row].start)
        } else {
            let start = rows[piece.row].start + piece.top;
            (start, start + piece.size)
        };
        let key = (wrapper, piece.row, piece.column);
        let range = wrapper_ranges
            .iter_mut()
            .find(|range| (range.0, range.1, range.2) == key);
        match (range, float) {
            (Some(_), true) => {}
            (Some(range), false) => (range.3, range.4) = (range.3.min(start), range.4.max(end)),
            (None, _) => wrapper_ranges.push((wrapper, piece.row, piece.column, start, end)),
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
            x: block_left(start, end - start),
            y: column_top(column),
            width: end - start,
            height: column_inline,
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
                width: own.iter().map(|range| range.4 - range.3).sum(),
                height: column_inline,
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
        let own: Vec<Piece> = pieces
            .iter()
            .copied()
            .filter(|piece| piece.item == order)
            .collect();
        let first = *own.first()?;
        let whole = item.block_size();
        // Where the child sits along its column, or along the container for
        // a spanner: past its inline-start margin.
        let room = if item.spanner {
            inline_size
        } else {
            column_inline
        };
        // A float stands at the line-left or line-right edge of its column,
        // which in a vertical writing mode is the top or the bottom.
        let inline_offset = if let Some(right) = item.float {
            // The line-left edge is the bottom where the inline axis runs up
            // the page.
            if right != (writing_mode == WritingMode::SidewaysLr) {
                room - item.margin.bottom - item.size.height
            } else {
                item.margin.top
            }
        } else if style.rtl {
            room - item.margin.bottom - item.size.height
        } else {
            item.margin.top
        };
        let top_of = |piece: &Piece| {
            if item.spanner {
                insets.top
            } else {
                column_top(piece.column)
            }
        };
        let row_start = |piece: &Piece| rows[piece.row].start;
        if item.child == index {
            // The container's own lines move from where they were laid out,
            // in one tall column, to their columns.
            for piece in &own {
                extend(
                    &mut reach,
                    FragmentRect {
                        x: block_left(row_start(piece) + piece.top, piece.size),
                        y: column_top(piece.column),
                        width: piece.size,
                        height: column_inline,
                    },
                );
            }
            let fragments = own
                .iter()
                .filter_map(|piece| {
                    let (line_start, line_end) = piece.lines?;
                    let shift = row_start(piece) + piece.origin;
                    Some(MulticolTextFragment {
                        line_start,
                        line_end,
                        fragmentainer: rows[piece.row].first_column + piece.column,
                        x: if right_to_left { -shift } else { shift },
                        y: column_top(piece.column) - insets.top,
                    })
                })
                .collect();
            if let Some(root) = tree.nodes[index].ifc.as_mut() {
                root.multicol_fragments = Some(fragments);
                root.multicol_fragment_origins_recorded = false;
                root.multicol_fragment_physical_offsets = true;
            }
            continue;
        }
        let mut layout = tree.nodes[item.child].layout;
        layout.order = order as u32;
        layout.size = item.size;
        // Percentages resolve against the inline size of the containing
        // block, the column (CSS Writing Modes 4 §7.2).
        let child_style = style_of(tree, item.child);
        layout.padding = child_style.padding().resolve_or_zero(Some(room));
        layout.border = child_style.border().resolve_or_zero(Some(room));
        layout.margin = item.margin;
        layout.location = Point {
            x: block_left(row_start(&first) + first.origin, whole),
            y: top_of(&first) + inline_offset,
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
        for (order_in_item, piece) in own.iter().enumerate() {
            let start = row_start(piece);
            let y = top_of(piece) + inline_offset;
            // The part of the box that the piece shows in its column.
            let shown = FragmentRect {
                x: block_left(start + piece.top, piece.size),
                y,
                width: piece.size,
                height: item.size.height,
            };
            let rect = if sliced {
                FragmentRect {
                    x: block_left(start + piece.origin, whole),
                    width: whole,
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
                        .find(|(key, _, _)| *key == (wrapper, piece.row, piece.column))
                })
                .map_or((container, (0.0, 0.0)), |&(_, record, rect)| {
                    (record, (rect.x, rect.y))
                });
            let clip = (own.len() > 1).then(|| {
                let column_y = column_top(piece.column);
                // A piece the box goes on after ends where it does, which
                // may be short of the column end; the last one shows what
                // overflows the box too.
                let block = if order_in_item + 1 < own.len() {
                    piece.top + piece.size
                } else {
                    rows[piece.row].block.max(piece.top + piece.size)
                };
                FragmentRect {
                    x: block_left(start, block) - shift.0,
                    y: column_y.min(y) - shift.1,
                    width: block,
                    height: (y + item.size.height).max(column_y + column_inline) - column_y.min(y),
                }
                .into()
            });
            let fragment = LayoutFragment {
                node_id: item.child,
                parent: Some(parent),
                fragmentainer: rows[piece.row].first_column + piece.column,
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
                    fragmentainer: rows[piece.row].first_column + piece.column,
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
        // The last row's rules run to the block-end edge of the content box.
        let length = if row_index + 1 == rows.len() {
            row.block.max(content_block - row.start)
        } else {
            row.block
        };
        let occupied: std::collections::BTreeSet<usize> = pieces
            .iter()
            .filter(|piece| {
                piece.row == row_index && piece.size > 0.0 && !items[piece.item].spanner
            })
            .map(|piece| piece.column)
            .collect();
        for &column in &occupied {
            if occupied.contains(&(column + 1)) {
                let middle = if context.rtl {
                    -context.column_gap / 2.0
                } else {
                    column_inline + context.column_gap / 2.0
                };
                gaps.push((
                    block_left(row.start, length),
                    column_top(column) + middle,
                    length,
                ));
            }
        }
    }
    tree.nodes[index].vertical_column_gaps = gaps;
    output.scrollable_overflow_rect = Edges {
        left: reach.left,
        right: reach.right,
        top: reach.top,
        bottom: reach.bottom,
    };
    // The reach is measured from the physical top-left corner, whatever the
    // direction of the container.
    output.overflow_origin = OverflowOrigin::Physical;
    Some(output)
}

/// The container's own lines as one paragraph, laid out at the inline size
/// of a column. The lines stand from the block-start edge of the content box.
fn own_paragraph(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    column_inline: f32,
    vertical_edges: f32,
) -> Option<Item> {
    let index = usize::from(node_id);
    tree.nodes[index].cache.clear();
    let input = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: None,
            height: Some(column_inline + vertical_edges),
        },
        known_dimensions_are_definite: Size {
            width: false,
            height: true,
        },
        available_space: Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::Definite(column_inline + vertical_edges),
        },
        ..inputs
    };
    crate::layout::dispatch::compute_ifc_root(tree, node_id, input, None);
    tree.nodes[index].cache.clear();
    let node = layout_node(tree, index);
    let root = node.ifc.as_ref()?;
    (root.boxes.is_empty() && root.generated_blocks.is_empty()).then_some(())?;
    let lines: Vec<(f32, f32)> = root
        .lines
        .as_ref()?
        .lines
        .iter()
        .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
        .collect();
    let end = lines.last()?.1;
    finite(&lines).then_some(())?;
    Some(Item {
        child: index,
        size: Size {
            width: end,
            height: column_inline,
        },
        margin: Edges::default(),
        block_margins: (0.0, 0.0),
        break_before: false,
        break_after: false,
        avoid_inside: false,
        lines: Some(lines),
        end_edge: 0.0,
        orphans: node.paragraph_orphans.max(1),
        widows: node.paragraph_widows.max(1),
        spanner: false,
        float: None,
        wrapper: None,
    })
}

/// Grow the scrollable overflow `reach` to hold `rect`.
fn extend(reach: &mut Edges<f32>, rect: FragmentRect) {
    reach.left = reach.left.min(rect.x);
    reach.right = reach.right.max(rect.x + rect.width);
    reach.top = reach.top.min(rect.y);
    reach.bottom = reach.bottom.max(rect.y + rect.height);
}

/// Whether every line extent of `lines` is finite, which breaking them
/// between columns needs.
fn finite(lines: &[(f32, f32)]) -> bool {
    lines
        .iter()
        .all(|(start, end)| start.is_finite() && end.is_finite())
}

/// Whether a box has border or padding on either end of the block axis,
/// which its pieces slice.
fn has_block_edge_insets(layout: &BoxLayout) -> bool {
    layout.border.left + layout.padding.left > 0.0
        || layout.border.right + layout.padding.right > 0.0
}
