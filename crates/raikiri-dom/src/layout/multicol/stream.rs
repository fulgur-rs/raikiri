//! The stream of a multicol container's content, broken into columns.
//!
//! The strategies that lay columns out by breaking one stream of children
//! share this: each child is an [`Item`] with its block size and, for a
//! paragraph, the block extents of its lines; [`place`] breaks the stream into
//! [`Piece`]s, one per column an item takes, and [`balanced_height`] finds the
//! least column length at which it fits a number of columns. What the
//! children are, and where each column stands, is up to the strategy.

use super::*;
use crate::fragment::FragmentRect;
use crate::layout::ifc::projection::REPLACED_BOX_TAGS;
use crate::node::NodeData;
use raikiri_layout_style::values::{ExpandedDimension, ExpandedLengthPercentageAuto};
use raikiri_style::property::{BreakBetween, BreakInside, DisplayValue};

/// A tolerance for comparing block offsets summed from layout units.
pub(super) const EPSILON: f32 = 0.01;

/// The most columns a box without lines is sliced into.
pub(super) const MAX_COLUMNS: usize = 1_024;

/// How many times the balancing search halves its interval.
pub(super) const BALANCE_STEPS: usize = 32;

/// A child of the container in the stream of the columns.
#[derive(Clone)]
pub(super) struct Item {
    pub(super) child: usize,
    /// The physical border box size the child was laid out at.
    pub(super) size: Size<f32>,
    /// The size of the border box along the block axis of the columns.
    pub(super) block: f32,
    /// The resolved physical margins of the child.
    pub(super) margin: Edges<f32>,
    /// The block-start and block-end margins.
    pub(super) block_margins: (f32, f32),
    /// Whether a forced column break comes before the child.
    pub(super) break_before: bool,
    /// Whether a forced column break comes after the child.
    pub(super) break_after: bool,
    /// Whether the child avoids a column break inside it (`break-inside`).
    pub(super) avoid_inside: bool,
    /// Whether nothing breaks the child (CSS Fragmentation 3 §4.1), such as
    /// a box with size containment, as in Chromium: it goes to the next
    /// column whole rather than break, and overflows a column it starts.
    pub(super) monolithic: bool,
    /// The block extents of the lines of a paragraph, measured from the
    /// block-start edge of its border box. `None` for a box with nothing
    /// rendered inside it.
    pub(super) lines: Option<Vec<(f32, f32)>>,
    /// The block-end padding and border of a paragraph, which a column
    /// break never splits.
    pub(super) end_edge: f32,
    pub(super) orphans: usize,
    pub(super) widows: usize,
    /// Whether the child spans all the columns (`column-span: all`).
    pub(super) spanner: bool,
    /// For a float, whether it floats to the line-right side of its column.
    pub(super) float: Option<bool>,
    /// The plain wrapper that holds the child, if any.
    pub(super) wrapper: Option<usize>,
    /// For a column container, the columns of its own that each of its
    /// pieces holds.
    pub(super) nested: Option<super::rows::NestedColumns>,
}

impl Item {
    /// The block size of the border box.
    pub(super) fn block_size(&self) -> f32 {
        self.block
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
pub(super) struct Piece {
    pub(super) item: usize,
    pub(super) column: usize,
    /// Where the piece starts, along the block axis from the start of the
    /// column.
    pub(super) top: f32,
    /// The block size of the piece.
    pub(super) size: f32,
    /// Where the block-start edge of the whole item would lie in the column:
    /// above the piece by what the pieces before it took.
    pub(super) origin: f32,
    /// The lines of a paragraph that the piece holds.
    pub(super) lines: Option<(usize, usize)>,
    /// The row of columns the piece is in: the run of children between
    /// spanners that it belongs to.
    pub(super) row: usize,
}

/// The pieces the stream of `items` breaks into, in columns `height` long
/// along the block axis, with the block offset at which the content of the
/// last column ends.
pub(super) fn place(items: &[Item], height: f32) -> (Vec<Piece>, f32) {
    place_in(items, &|_| height)
}

/// [`place`] in columns of the lengths `heights` gives each column by its
/// number, as when the first row of columns starts part of the way down the
/// room of a row.
pub(super) fn place_in(items: &[Item], heights: &dyn Fn(usize) -> f32) -> (Vec<Piece>, f32) {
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
            && (used >= heights(column) - EPSILON
                || follows_content
                    && (item.avoid_inside || item.monolithic)
                    && used + item.block_size() > heights(column) + EPSILON)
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
                    let room = (heights(column) - used).max(0.0);
                    // The last column there may be takes the rest, which
                    // bounds the pieces of a box however long it is. Nothing
                    // breaks a monolithic box.
                    let take = if room <= EPSILON && used <= 0.0
                        || column + 1 >= MAX_COLUMNS
                        || item.monolithic
                    {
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
                    let height = heights(column);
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
                    heights,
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
pub(super) fn place_tail(
    pieces: &mut Vec<Piece>,
    (index, count): (usize, usize),
    (mut offset, end): (f32, f32),
    edge_start: f32,
    (column, used): (&mut usize, &mut f32),
    heights: &dyn Fn(usize) -> f32,
) {
    while end - offset > EPSILON {
        let room = (heights(*column) - *used).max(0.0);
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

/// Two adjoining margins collapsed into one (CSS 2, 8.3.1).
pub(super) fn collapse(a: f32, b: f32) -> f32 {
    a.max(0.0).max(b.max(0.0)) + a.min(0.0).min(b.min(0.0))
}

/// How many columns `pieces` take.
pub(super) fn columns_taken(pieces: &[Piece]) -> usize {
    pieces.last().map_or(1, |piece| piece.column + 1)
}

/// How far the content of each column runs when only forced breaks divide
/// the stream.
pub(super) fn unbroken_column_ends(items: &[Item]) -> Vec<f32> {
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

/// The least length of a column that `items` balance in: the longest line,
/// the orphans and the widows of each paragraph, and each box that avoids a
/// break inside it or that nothing breaks. `keeps_margin` says whether the
/// first item keeps its block-start margin, which an unforced column break
/// before it truncates; an item after a forced break keeps its margin too.
pub(super) fn least_column_length(items: &[Item], keeps_margin: bool) -> f32 {
    let leading = |index: usize, item: &Item| {
        let kept = if index == 0 {
            keeps_margin
        } else {
            item.break_before || items[index - 1].break_after
        };
        if kept { item.block_margins.0 } else { 0.0 }
    };
    // A line never breaks, and the columns are first made long enough to
    // hold the orphans and the widows of each paragraph, as in Chromium.
    // The first piece of a paragraph holds its block-start edges, and the
    // first item of the stream its block-start margin too; the last piece
    // holds the block-end edges.
    items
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
            let margin = leading(index, item);
            let (spare, edge) = item.tail(lines[count - 1].1);
            let trailing = if spare > EPSILON { 0.0 } else { edge };
            Some(
                tallest
                    .max(margin + lines[orphans - 1].1)
                    .max(lines[count - 1].1 + trailing - lines[count - widows].0),
            )
        })
        // A box that avoids a break inside it, or that nothing breaks, is
        // first given a column of its own length, and of its margin where the
        // column keeps that.
        .chain(
            items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.avoid_inside || item.monolithic)
                .map(|(index, item)| leading(index, item) + item.block_size()),
        )
        .fold(0.0f32, f32::max)
}

/// The least column block size, up to `limit`, at which the stream of
/// `items` fits `count` columns.
pub(super) fn balanced_height(items: &[Item], count: usize, limit: Option<f32>) -> f32 {
    let floor = least_column_length(items, true);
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

/// What a strategy takes into the stream besides blocks in flow.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Accepts {
    /// A spanner in a wrapper, which splits the wrapper's pieces around it.
    pub(super) spanners_in_wrappers: bool,
    /// Whether the block axis of the columns is the physical y axis, as in a
    /// horizontal writing mode, rather than x.
    pub(super) block_axis_is_y: bool,
}

/// Add `child` of the container `index`, or of a wrapper in it, to the boxes
/// `placed` in the stream of the columns, or the boxes a wrapper holds in its
/// place, where `wrappers` allows one; `None` when the strategy does not
/// take the child. `floated` records a float, after which nothing may come.
pub(super) fn place_child(
    tree: &LayoutSession<'_>,
    index: usize,
    child: usize,
    (wrappers, accepts): (bool, Accepts),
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
        || !wrappers && !accepts.spanners_in_wrappers && spanning::is_spanner(tree, child)
        || node.display() != DisplayValue::Block
        // A float of an automatic inline size shrinks to fit its content,
        // which the layout of the child here does not do.
        || float && style.size().height == Dimension::auto()
        || node.layout_position() != Position::Static
        || style.overflow().x != Overflow::Visible
        || style.overflow().y != Overflow::Visible
        || node.has_before_or_after_content
        || node.used_writing_mode != tree.nodes[index].used_writing_mode
        || node.is_multicol_container()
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
        || !wrappers && leans_on_its_wrapper(&style, accepts.block_axis_is_y)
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
            place_child(
                tree,
                index,
                nested,
                (false, accepts),
                (&mut *placed, &mut *floated),
            )?;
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
/// block would reproduce neither. `block_axis_is_y` names the physical axis
/// that the columns flow along.
pub(super) fn leans_on_its_wrapper(style: &LayoutStyleView<'_>, block_axis_is_y: bool) -> bool {
    let (size, min, max, margin) = (
        style.size(),
        style.min_size(),
        style.max_size(),
        style.margin(),
    );
    let (size, min, max, margins) = if block_axis_is_y {
        (
            size.height,
            min.height,
            max.height,
            [margin.top, margin.bottom],
        )
    } else {
        (
            size.width,
            min.width,
            max.width,
            [margin.left, margin.right],
        )
    };
    matches!(
        size.expand(),
        ExpandedDimension::Percent(_)
            | ExpandedDimension::Calc(_)
            | ExpandedDimension::FitContentPercent(_)
            | ExpandedDimension::FitContentCalc(_)
    ) || [min, max].iter().any(|value| {
        matches!(
            value.expand(),
            ExpandedLengthPercentageAuto::Percent(_) | ExpandedLengthPercentageAuto::Calc(_)
        )
    }) || margins.iter().any(|margin| match margin.expand() {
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
pub(super) fn is_plain_wrapper(tree: &LayoutSession<'_>, index: usize, id: usize) -> bool {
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
pub(super) fn wrapper_of(tree: &LayoutSession<'_>, index: usize, child: usize) -> Option<usize> {
    tree.nodes[child].parent.filter(|&parent| {
        parent != index && layout_node(tree, parent).display() == DisplayValue::Block
    })
}

/// Whether `id` has a child that renders: an element or text that is not
/// collapsible white space.
pub(super) fn has_rendered_children(tree: &LayoutSession<'_>, id: usize) -> bool {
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
pub(super) fn holds_only_text(tree: &LayoutSession<'_>, id: usize) -> bool {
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
pub(super) fn container_insets(tree: &LayoutSession<'_>, index: usize, basis: f32) -> Edges<f32> {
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

/// Grow the scrollable overflow `reach` to hold `rect`.
pub(super) fn extend(reach: &mut Edges<f32>, rect: FragmentRect) {
    reach.left = reach.left.min(rect.x);
    reach.right = reach.right.max(rect.x + rect.width);
    reach.top = reach.top.min(rect.y);
    reach.bottom = reach.bottom.max(rect.y + rect.height);
}

/// Whether every line extent of `lines` is finite, which breaking them
/// between columns needs.
pub(super) fn finite(lines: &[(f32, f32)]) -> bool {
    lines
        .iter()
        .all(|(start, end)| start.is_finite() && end.is_finite())
}
