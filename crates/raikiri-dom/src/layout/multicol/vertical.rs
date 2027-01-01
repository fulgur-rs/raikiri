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

use super::stream::*;
use super::*;
use crate::fragment::{FragmentRect, LayoutFragment};
use crate::layout::protocol::OverflowOrigin;
use crate::node::MulticolTextFragment;
use raikiri_style::property::{BreakBetween, BreakInside, WritingMode};

#[cfg(test)]
mod tests;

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
        place_child(
            tree,
            index,
            child,
            (true, Accepts::default()),
            (&mut placed, &mut floated),
        )?;
    }
    (!placed.is_empty()).then_some(placed)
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
            block: output.size.width,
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
            monolithic: false,
            lines,
            end_edge,
            orphans: node.paragraph_orphans.max(1),
            widows: node.paragraph_widows.max(1),
            spanner,
            float,
            wrapper: wrapper_of(tree, index, child),
            nested: None,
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
        let last_column = occupied.last().copied().unwrap_or(0);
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
                    // The gaps of the row run up to its last column of
                    // content, overflow columns included.
                    crate::gap_decorations::GapIndex::new(column, last_column, false),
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
        block: end,
        margin: Edges::default(),
        block_margins: (0.0, 0.0),
        break_before: false,
        break_after: false,
        avoid_inside: false,
        monolithic: false,
        lines: Some(lines),
        end_edge: 0.0,
        orphans: node.paragraph_orphans.max(1),
        widows: node.paragraph_widows.max(1),
        spanner: false,
        float: None,
        wrapper: None,
        nested: None,
    })
}

/// Whether a box has border or padding on either end of the block axis,
/// which its pieces slice.
fn has_block_edge_insets(layout: &BoxLayout) -> bool {
    layout.border.left + layout.padding.left > 0.0
        || layout.border.right + layout.padding.right > 0.0
}
