//! Column spanners in the paragraph of a multicol container.
//!
//! A multicol container that holds text or inline boxes next to a
//! `column-span: all` block is the root of one paragraph, and the spanner is a
//! block box of it. The lines of the paragraph are broken at the width of a
//! column. A spanner ends the lines above it and starts the lines below it, so
//! the lines between two spanners form a group that is balanced over the
//! columns on its own, and the spanner crosses all of them below the group
//! above (CSS Multi-column Layout 1, 6.1).
//!
//! The other blocks of the paragraph stand among its lines, in anonymous
//! blocks of their own (CSS 2, 9.2.1.1): they are laid out at the width of a
//! column with the lines, and go with them to the columns of their group. A
//! column end cuts a block with nothing in it but its own block size, and the
//! rest of it goes on in the next column. It breaks a plain block that holds
//! only lines between them, with the borders and padding above and below the
//! lines going with the first and the last, and between the lines of the
//! blocks of a plain block that holds only such blocks, with its own borders
//! and padding above and below them going with the content next to them,
//! which paints a piece in each column it reaches, as Chromium does; any
//! other block moves whole.

use super::*;
use crate::fragment::MulticolGroup;
use crate::layout::ifc::boxes::{IfcBox, IfcBoxKind, place_block_across};
use crate::layout::ifc::flow::FlowGeometry;
use crate::layout::ifc::root::{BlockBox, IfcLines, IfcRoot};
use crate::layout::protocol::CollapsibleMarginSet;

/// Whether the paragraph `root` of the multicol container `idx` is laid out in
/// groups of columns around its blocks: it holds at least one block, and no
/// float or out-of-flow box, which would need a place in the columns of its
/// own. A block that is not a spanner is cut only if it is empty or holds
/// only lines, and otherwise moves whole to a column, so it may neither force
/// a break in the
/// columns, nor hold a float that the lines after it would flow around where
/// it was first laid out.
pub(crate) fn supports(tree: &LayoutSession<'_>, idx: usize, root: &IfcRoot) -> bool {
    tree.nodes
        .multicol_style(idx)
        .is_some_and(|style| style.horizontal)
        && root.generated_blocks.is_empty()
        && root.boxes.iter().any(|box_| box_.kind == IfcBoxKind::Block)
        && root.boxes.iter().all(|box_| match box_.kind {
            IfcBoxKind::Atomic | IfcBoxKind::Block => true,
            IfcBoxKind::Float | IfcBoxKind::OutOfFlow => false,
        })
        && !multicol_has_out_of_flow_descendant(tree, idx)
        && root.boxes.iter().all(|box_| {
            box_.kind != IfcBoxKind::Block
                || spanning::is_spanner(tree, box_.node)
                || moves_whole(tree, box_.node)
        })
}

/// Whether the block `node` among the lines of a paragraph can move to a
/// column as one piece: it forces no break in the columns, and no float
/// inside it shares the float context of the paragraph.
fn moves_whole(tree: &LayoutSession<'_>, node: usize) -> bool {
    let own = &tree.nodes[node];
    if sets_break_in_columns(own.break_before) || sets_break_in_columns(own.break_after) {
        return false;
    }
    let mut pending = own.children.clone();
    while let Some(child) = pending.pop() {
        if is_floated(tree, child) {
            return false;
        }
        pending.extend_from_slice(&tree.nodes[child].children);
    }
    true
}

/// Retire the pieces that the column ends cut the empty blocks of the
/// paragraph into, for a layout of it that does not place them in
/// groups of columns.
pub(crate) fn retire_pieces(tree: &mut LayoutSession<'_>, boxes: &[IfcBox]) {
    for box_ in boxes {
        if box_.kind != IfcBoxKind::Block {
            continue;
        }
        if lineless::slices_among_lines(tree, box_.node) {
            tree.fragment_tree.retire_previous_roots(box_.node);
        } else if lineless::splits_between_lines(tree, box_.node) {
            for node in std::iter::once(box_.node).chain(blocks_of_lines_within(tree, box_.node)) {
                tree.fragment_tree.retire_previous_roots(node);
                forget_columns(tree, node);
            }
        }
    }
}

/// The lines of `node`, a block among the lines of a paragraph that a column
/// end may break between them: a plain block that holds nothing but lines,
/// whose height is that of its lines with the borders and padding around
/// them, and that does not keep itself whole by other means than avoiding
/// breaks inside it. `None` for any other block.
fn lines_between_breaks<'a>(tree: &'a LayoutSession<'_>, node: usize) -> Option<&'a IfcLines> {
    let lines = tree.nodes[node].ifc.as_ref()?.lines.as_ref()?;
    (holds_only_lines(tree, node) && lines.block_line_starts.is_empty() && !lines.lines.is_empty())
        .then_some(lines)
}

/// Whether `node` is a plain block whose content is lines with no box among
/// them, which a column end may break between once they are laid out (see
/// [`lines_between_breaks`]).
fn holds_only_lines(tree: &LayoutSession<'_>, node: usize) -> bool {
    tree.nodes[node]
        .ifc
        .as_ref()
        .is_some_and(|root| root.boxes.is_empty() && root.generated_blocks.is_empty())
        && lineless::splits_between_lines(tree, node)
}

/// Whether a column end may break between the lines of the block `node`
/// of a paragraph placed in columns: one that holds lines, or only blocks
/// that a column end may break between the lines of (see [`nested_blocks`]).
pub(crate) fn breaks_between_lines(tree: &LayoutSession<'_>, node: usize) -> bool {
    tree.nodes[node].ifc.is_some() && lineless::splits_between_lines(tree, node)
        || nested_blocks(tree, node).is_some()
}

/// How deep the blocks that [`nested_blocks`] looks through may nest, so that
/// a deep tree of them keeps the check cheap.
const MAX_NESTED_DEPTH: usize = 8;

/// The blocks of `node`, a block among the lines of a paragraph that a column
/// end may break inside between the lines of the blocks it holds, as in
/// Chromium: a plain block whose height follows its blocks, and that holds
/// nothing but blocks of lines (see [`lines_between_breaks`]) or blocks like
/// itself, which a layout of it lays out in full. `None` for any other block.
/// The margins between its blocks are cut where a column ends between them,
/// as any margins at a break are (CSS Fragmentation 3, 5.2), and its border
/// and padding above and below them keep to the content next to them (see
/// [`edge_pair`]). Where it reaches more than one column, it paints a piece
/// in each (see [`record_nests`]), which slices its border and padding.
fn nested_blocks(tree: &LayoutSession<'_>, node: usize) -> Option<Vec<usize>> {
    nested_blocks_at(tree, node, 0)
}

/// [`nested_blocks`] for a block `depth` levels below the paragraph's own.
fn nested_blocks_at(tree: &LayoutSession<'_>, node: usize, depth: usize) -> Option<Vec<usize>> {
    let own = &tree.nodes[node];
    if depth >= MAX_NESTED_DEPTH
        || own.ifc.is_some()
        || !lineless::splits_between_lines(tree, node)
        || lineless::avoids_column_breaks_inside(tree, node)
    {
        return None;
    }
    let mut blocks = Vec::new();
    for child in flow_children(tree, node) {
        let child_node = &tree.nodes[child];
        if !child_node.is_in_document() || child_node.is_display_none() {
            continue;
        }
        // Only white space that collapses away generates nothing.
        if let NodeData::Text(text) = &child_node.data
            && text
                .text_content
                .trim_matches([' ', '\t', '\n', '\r', '\x0c'])
                .is_empty()
        {
            continue;
        }
        // Each block is laid out by `node`, which places it from its own
        // border box. A negative margin on the left or right takes it past
        // that box, and its pieces paint there as well, as in Chromium.
        if tree.taffy_parent_of(child) != Some(node)
            || !holds_only_lines(tree, child) && nested_blocks_at(tree, child, depth + 1).is_none()
        {
            return None;
        }
        blocks.push(child);
    }
    (!blocks.is_empty()).then_some(blocks)
}

/// The blocks of lines inside `node`, at any depth, when it is a block that
/// [`nested_blocks`] looks through; none otherwise.
fn blocks_of_lines_within(tree: &LayoutSession<'_>, node: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut pending = nested_blocks(tree, node).unwrap_or_default();
    while let Some(block) = pending.pop() {
        if holds_only_lines(tree, block) {
            found.push(block);
        } else {
            pending.extend(nested_blocks(tree, block).unwrap_or_default());
        }
    }
    found
}

/// Whether the block `node` of a paragraph is a column spanner, which the
/// lines of the paragraph leave room for only once they are in columns.
pub(crate) fn is_spanner(tree: &LayoutSession<'_>, node: usize) -> bool {
    spanning::is_spanner(tree, node)
}

/// The columns of the groups of a paragraph, the height they and the spanners
/// between them need, and the baselines the container exports.
pub(crate) struct Groups {
    pub(crate) fragments: Vec<MulticolTextFragment>,
    pub(crate) height: f32,
    /// The first baseline of the first line or spanner that has one, from the
    /// top of the content box.
    pub(crate) first_baseline: Option<f32>,
    /// The last baseline of the last group or spanner that has one, measured
    /// like `first_baseline`: for a group, the lowest of the last baselines of
    /// its columns, as in Chromium.
    pub(crate) last_baseline: Option<f32>,
}

/// The alphabetic baseline of the line `index` of `lines`, from the top of the
/// content box, given the columns that hold it. The lines of a paragraph that
/// is laid out in groups are horizontal, which stand on the alphabetic
/// baseline.
fn line_baseline(lines: &IfcLines, columns: &[MulticolTextFragment], index: usize) -> Option<f32> {
    let column = columns
        .iter()
        .find(|column| (column.line_start..column.line_end).contains(&index))?;
    let first = lines.lines.get(column.line_start)?;
    let line = lines.lines.get(index)?;
    Some(
        column.y + line.block_offset() - first.block_offset()
            + line.baseline(shodo::geometry::BaselineKind::Alphabetic),
    )
}

/// The lowest of the baselines of the last lines of `columns`, from the top
/// of the content box: the last baseline of a paragraph laid out in them, as
/// in Chromium, where the last column need not hold the lowest line.
pub(crate) fn columns_last_baseline(
    lines: &IfcLines,
    columns: &[MulticolTextFragment],
) -> Option<f32> {
    columns
        .iter()
        .filter(|column| column.line_end > column.line_start)
        .filter_map(|column| line_baseline(lines, columns, column.line_end - 1))
        .reduce(f32::max)
}

/// Place the groups of the lines of the paragraph `lines`, broken at the width
/// of a column, in columns, and the spanners that separate them across
/// `width`, the width of the content box of the container.
pub(crate) fn arrange(
    tree: &mut LayoutSession<'_>,
    owner: usize,
    lines: &IfcLines,
    context: FragmentationContext,
    geometry: FlowGeometry,
    width: f32,
    perform: bool,
) -> Groups {
    let across = FlowGeometry {
        width,
        content_size: shodo::geometry::PhysicalSize {
            width,
            ..geometry.content_size
        },
        blocks_apart: false,
        ..geometry
    };
    let mut fragments = Vec::new();
    // The rules between the columns run along each group, not across the
    // spanners between them.
    if perform {
        tree.nodes.clear_column_groups(owner);
    }
    let mut y = 0.0;
    let mut pending = CollapsibleMarginSet::ZERO;
    let mut first_baseline = None;
    let mut last_baseline = None;
    let mut start = 0;
    // The blocks between the lines of the group being collected, with the
    // index of the first line after each.
    let mut blocks = Vec::new();
    for end in 0..=lines.block_line_starts.len() {
        let entry = lines.block_line_starts.get(end).copied();
        if let Some((node, after)) = entry
            && !spanning::is_spanner(tree, node)
        {
            blocks.push((node, after, end));
            continue;
        }
        let spanner = entry.map(|(node, _)| node);
        let stop = entry.map_or(lines.lines.len(), |(_, line)| line);
        if stop > start || !blocks.is_empty() {
            // The margins below a spanner reach the lines that follow it. The
            // line engine keeps the positions of lines on a 1/64 px grid.
            y = ((y + pending.resolve()) * 64.0).round() / 64.0;
            pending = CollapsibleMarginSet::ZERO;
            // A group above a spanner is balanced even under `column-fill:
            // auto`, which fills the columns of the last one. In a container
            // whose height is bounded, each group has what the groups and
            // spanners above it leave of that height (CSS Multi-column 1,
            // 7.1 and 8.1), and at least a pixel, as in Chromium: each of
            // its columns then holds a line.
            let group = FragmentationContext {
                column_fill: if spanner.is_some() {
                    ColumnFillValue::Balance
                } else {
                    context.column_fill
                },
                available_height: context.available_height.map(|height| (height - y).max(1.0)),
                ..context
            };
            let (mut columns, height, occupied, baseline, last) = if blocks.is_empty() {
                let (columns, height) = group_column_fragments(lines, start..stop, group, y);
                let occupied = columns.iter().map(|column| column.fragmentainer).collect();
                let baseline = (stop > start)
                    .then(|| line_baseline(lines, &columns, start))
                    .flatten();
                let last = columns_last_baseline(lines, &columns);
                (columns, height, occupied, baseline, last)
            } else {
                let Units {
                    units,
                    origin,
                    end,
                    nests,
                } = units_of(tree, lines, start..stop, &blocks);
                let placed = place_units(&units, origin, end, group, y);
                if perform {
                    move_blocks(tree, &units, &nests, &placed, group);
                }
                let baseline = units_first_baseline(lines, &units, &placed, &blocks);
                let last = units_last_baseline(lines, &units, &placed, &blocks);
                let occupied = placed.occupied().into_iter().collect();
                (placed.fragments, placed.height, occupied, baseline, last)
            };
            blocks.clear();
            if perform {
                tree.nodes
                    .column_results_mut(owner)
                    .multicol_groups
                    .push(MulticolGroup {
                        // Balanced columns are as tall as the group; those that
                        // fill in turn reach the height the group has.
                        context: FragmentationContext {
                            origin_x: geometry.edges.0,
                            origin_y: geometry.top_edge + y,
                            available_height: group
                                .available_height
                                .filter(|_| group.column_fill == ColumnFillValue::Auto),
                            ..group
                        },
                        height,
                        occupied,
                        slice: None,
                        run_start: None,
                        min_height: 0.0,
                    });
            }
            first_baseline = first_baseline.or(baseline);
            last_baseline = last.or(last_baseline);
            fragments.append(&mut columns);
            y += height;
        }
        if let Some(node) = spanner {
            if perform {
                spanning::clear_column_state(tree, node);
            }
            let placed = place_block_across(tree, node, y, pending, across, perform);
            first_baseline = first_baseline.or(placed.first_baseline);
            last_baseline = placed.last_baseline.or(last_baseline);
            (y, pending) = (placed.next_y, placed.pending);
        }
        start = stop;
    }
    Groups {
        fragments,
        height: y + pending.resolve(),
        first_baseline,
        last_baseline,
    }
}

/// What the columns of a group place, in the order of the paragraph: a line,
/// or a block between its lines.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Line(usize),
    Block(usize),
    /// A block with nothing in it but its own block size, which the column
    /// ends cut, as CSS Fragmentation 3, 4.4 allows: the rest of it goes on
    /// at the top of the next column. With whether it avoids breaks inside
    /// it, which leaves it whole unless it starts its column.
    Leaf(usize, bool),
    /// A line of a block that holds nothing but lines, which a column end
    /// may break between (CSS Fragmentation 3, 4.4): its index in the block,
    /// its offset in the block's content box, its baseline below its top,
    /// whether the block avoids breaks inside it, and the `orphans` and
    /// `widows` of the block.
    Inner {
        node: usize,
        line: usize,
        offset: f32,
        baseline: f32,
        avoid: bool,
        orphans: usize,
        widows: usize,
    },
    /// The border and padding of such a block above its lines, when `top`,
    /// or below them. Each goes with the line next to it, and a column end
    /// comes between the two only where the first of them starts the
    /// column, as in Chromium: see [`edge_pair`].
    Edge {
        node: usize,
        top: bool,
        avoid: bool,
    },
    /// The border and padding of a block that [`nested_blocks`] looks
    /// through, above its blocks when `top`, or below them. Like an
    /// [`Unit::Edge`], each keeps to the content next to it.
    NestEdge {
        node: usize,
        top: bool,
    },
}

impl Unit {
    /// The block a block unit stands for; `None` for a line, of the
    /// paragraph or of a block.
    fn block(self) -> Option<usize> {
        match self {
            Unit::Line(_) | Unit::Inner { .. } | Unit::Edge { .. } | Unit::NestEdge { .. } => None,
            Unit::Block(node) | Unit::Leaf(node, _) => Some(node),
        }
    }

    /// The `orphans` and `widows` of the run of lines the unit falls in, of
    /// the paragraph's `context` or of its block.
    fn keeps(self, context: FragmentationContext) -> (usize, usize) {
        match self {
            Unit::Inner {
                orphans, widows, ..
            } => (orphans, widows),
            _ => (context.orphans, context.widows),
        }
    }
}

/// Where the line layout of `lines` put the block `node`, the `index`th
/// block of the paragraph.
fn block_box(lines: &IfcLines, index: usize, node: usize) -> BlockBox {
    lines
        .block_boxes
        .get(index)
        .filter(|entry| entry.node == node)
        .or_else(|| lines.block_boxes.iter().find(|entry| entry.node == node))
        .copied()
        .unwrap_or(BlockBox {
            node,
            top: 0.0,
            bottom: 0.0,
            end: 0.0,
            first_baseline: None,
            last_baseline: None,
            start: 0.0,
        })
}

/// The units of the group of `lines` in `range` with the `blocks` among them,
/// each with its block-start and block-end offsets from the content box. A
/// block comes with the index of the first line after it and its index among
/// the blocks of the paragraph. A block that starts the group keeps the
/// margins above it in the first column, which no break precedes, so the
/// group starts where the content before it ends: the `origin`. The `end` is
/// the offset where the content of the group ends, below the margins of a
/// block that ends it. A block that holds blocks of lines has no unit of its
/// own, but a nest that its blocks' units stand in.
fn units_of(
    tree: &LayoutSession<'_>,
    lines: &IfcLines,
    range: std::ops::Range<usize>,
    blocks: &[(usize, usize, usize)],
) -> Units {
    let mut units = Vec::with_capacity(range.len() + blocks.len());
    let mut end = 0.0;
    let mut origin = None;
    let mut pending = blocks.iter().peekable();
    let mut nests = Vec::new();
    let mut push_blocks_before = |line: usize,
                                  units: &mut Vec<(Unit, f32, f32)>,
                                  nests: &mut Vec<Nest>,
                                  origin: &mut Option<f32>,
                                  end: &mut f32| {
        while let Some(&(node, _, index)) = pending.next_if(|&&(_, after, _)| after <= line) {
            let block = block_box(lines, index, node);
            origin.get_or_insert(block.start);
            if let Some(inner) = lines_between_breaks(tree, node) {
                push_lines(tree, node, inner, (block.top, block.bottom), units);
                *end = block.end;
                continue;
            }
            if nested_blocks(tree, node).is_some()
                && blocks_of_lines_within(tree, node)
                    .into_iter()
                    .all(|block| lines_between_breaks(tree, block).is_some())
            {
                push_nested(tree, node, None, block.top, units, nests);
                *end = block.end;
                continue;
            }
            let unit = if lineless::slices_among_lines(tree, node) {
                Unit::Leaf(node, lineless::avoids_column_breaks_inside(tree, node))
            } else {
                Unit::Block(node)
            };
            units.push((unit, block.top, block.bottom));
            *end = block.end;
        }
    };
    for index in range.clone() {
        push_blocks_before(index, &mut units, &mut nests, &mut origin, &mut end);
        let line = &lines.lines[index];
        origin.get_or_insert(line.block_offset());
        end = line.block_offset() + line.block_size();
        units.push((Unit::Line(index), line.block_offset(), end));
    }
    push_blocks_before(usize::MAX, &mut units, &mut nests, &mut origin, &mut end);
    Units {
        units,
        origin: origin.unwrap_or(0.0),
        end,
        nests,
    }
}

/// A block that [`nested_blocks`] looks through, among the units of a group:
/// the block, the one of them it stands in, if any, the range of its units,
/// where its border box stands, and its blocks of lines, whose units are among
/// its own.
struct Nest {
    node: usize,
    parent: Option<usize>,
    first: usize,
    end: usize,
    /// The offsets of its border box from the content box of the container,
    /// where the flow puts it, and its block size.
    top: f32,
    height: f32,
    place: InParent,
    blocks_of_lines: Vec<(usize, InParent)>,
}

/// Where a block stands in the border box of the block that holds it, apart
/// from the flow: its inline offset, and its relative block offset.
#[derive(Clone, Copy)]
struct InParent {
    x: f32,
    relative_y: f32,
}

impl InParent {
    fn of(tree: &LayoutSession<'_>, node: usize) -> Self {
        Self {
            x: tree.nodes[node].layout.location.x,
            relative_y: relative_offset_y(tree, node),
        }
    }
}

/// The units of a group, as [`units_of`] gives them.
struct Units {
    units: Vec<(Unit, f32, f32)>,
    origin: f32,
    end: f32,
    nests: Vec<Nest>,
}

/// Push the units of `node`, a block that holds nothing but the lines
/// `inner`, whose border box spans `(top, bottom)` in the content box of the
/// container: the border and padding above its lines, each line, and the
/// border and padding below them.
fn push_lines(
    tree: &LayoutSession<'_>,
    node: usize,
    inner: &IfcLines,
    (top, bottom): (f32, f32),
    units: &mut Vec<(Unit, f32, f32)>,
) {
    let count = inner.lines.len();
    // The border and padding above the lines and below them stand apart
    // from the lines.
    let layout = &tree.nodes[node].layout;
    let content_top = top + layout.border.top + layout.padding.top;
    let avoid = lineless::avoids_column_breaks_inside(tree, node);
    if content_top > top {
        let edge = Unit::Edge {
            node,
            top: true,
            avoid,
        };
        units.push((edge, top, content_top));
    }
    let mut content_bottom = content_top;
    for (line, entry) in inner.lines.iter().enumerate() {
        let line_top = content_top + entry.block_offset();
        let line_bottom = line_top + entry.block_size();
        // The last line ends the content box.
        content_bottom = if line + 1 == count {
            line_bottom.max(bottom - layout.border.bottom - layout.padding.bottom)
        } else {
            line_bottom
        };
        let unit = Unit::Inner {
            node,
            line,
            offset: entry.block_offset(),
            avoid,
            baseline: entry.baseline(shodo::geometry::BaselineKind::Alphabetic),
            orphans: tree.nodes[node].paragraph_orphans,
            widows: tree.nodes[node].paragraph_widows,
        };
        units.push((unit, line_top, content_bottom));
    }
    if bottom > content_bottom {
        let edge = Unit::Edge {
            node,
            top: false,
            avoid,
        };
        units.push((edge, content_bottom, bottom));
    }
}

/// The block offset that `position: relative` gives the block `node`, which
/// layout puts in its location; 0 for a block positioned otherwise.
pub(super) fn relative_offset_y(tree: &LayoutSession<'_>, node: usize) -> f32 {
    if *tree.nodes[node].position() != PositionValue::Relative {
        return 0.0;
    }
    crate::layout::used_relative_offset_for_layout(tree.document, tree.style_views.cascade(), node)
        .1
}

/// Push the units of the blocks of `node`, a block that [`nested_blocks`]
/// looks through, whose border box starts at `top` in the content box of the
/// container and that stands in the block `parent` of the same kind, if any.
/// Its own units are those of its blocks, each at the offset of its border box
/// in that of `node`.
fn push_nested(
    tree: &LayoutSession<'_>,
    node: usize,
    parent: Option<usize>,
    top: f32,
    units: &mut Vec<(Unit, f32, f32)>,
    nests: &mut Vec<Nest>,
) {
    let at = nests.len();
    nests.push(Nest {
        node,
        parent,
        first: units.len(),
        end: units.len(),
        top,
        height: tree.nodes[node].layout.size.height,
        place: InParent::of(tree, node),
        blocks_of_lines: Vec::new(),
    });
    let own = tree.nodes[node].layout;
    let (above, below) = (
        own.border.top + own.padding.top,
        own.border.bottom + own.padding.bottom,
    );
    if above > 0.0 {
        let edge = Unit::NestEdge { node, top: true };
        units.push((edge, top, top + above));
    }
    for block in nested_blocks(tree, node).unwrap_or_default() {
        let layout = &tree.nodes[block].layout;
        let place = InParent::of(tree, block);
        // The block stands where the flow puts it, which its relative
        // offset, part of its location, does not move.
        let block_top = top + layout.location.y - place.relative_y;
        // The caller checked that each block of lines has its lines.
        if let Some(inner) = lines_between_breaks(tree, block) {
            push_lines(
                tree,
                block,
                inner,
                (block_top, block_top + layout.size.height),
                units,
            );
            nests[at].blocks_of_lines.push((block, place));
        } else {
            push_nested(tree, block, Some(node), block_top, units, nests);
        }
    }
    if below > 0.0 {
        let bottom = top + own.size.height;
        let edge = Unit::NestEdge { node, top: false };
        units.push((edge, bottom - below, bottom));
    }
    nests[at].end = units.len();
}

/// The last baseline of `units` once `placed` in columns, measured like
/// [`units_first_baseline`]: the lowest of the baselines of its lines and of
/// the last baselines of its blocks among `blocks`, wherever their columns
/// put them, as in Chromium.
fn units_last_baseline(
    lines: &IfcLines,
    units: &[(Unit, f32, f32)],
    placed: &PlacedUnits,
    blocks: &[(usize, usize, usize)],
) -> Option<f32> {
    let indices: std::collections::HashMap<usize, usize> = blocks
        .iter()
        .map(|&(node, _, index)| (node, index))
        .collect();
    units
        .iter()
        .zip(&placed.columns)
        .filter_map(|(&(unit, top, _), &(_, dy))| match unit {
            Unit::Line(line) => lines.lines.get(line).map(|line| {
                line.block_offset() + dy + line.baseline(shodo::geometry::BaselineKind::Alphabetic)
            }),
            Unit::Inner { baseline, .. } => Some(top + baseline + dy),
            Unit::Edge { .. } | Unit::NestEdge { .. } => None,
            Unit::Block(node) | Unit::Leaf(node, _) => indices
                .get(&node)
                .and_then(|&index| block_box(lines, index, node).last_baseline)
                .map(|baseline| baseline + dy),
        })
        .reduce(f32::max)
}

/// The first baseline of `units` once `placed` in columns, from the top of
/// the content box: the highest of the first baselines of the columns, each
/// that of its first line or block among `blocks` that has one, as in
/// Chromium.
fn units_first_baseline(
    lines: &IfcLines,
    units: &[(Unit, f32, f32)],
    placed: &PlacedUnits,
    blocks: &[(usize, usize, usize)],
) -> Option<f32> {
    let indices: std::collections::HashMap<usize, usize> = blocks
        .iter()
        .map(|&(node, _, index)| (node, index))
        .collect();
    let mut done = std::collections::BTreeSet::new();
    let mut highest: Option<f32> = None;
    for (&(unit, top, _), &(column, dy)) in units.iter().zip(&placed.columns) {
        if done.contains(&column) {
            continue;
        }
        // `dy` takes a unit to its column, so neither lookup scans the
        // fragments or blocks of the group.
        let baseline = match unit {
            Unit::Line(line) => lines.lines.get(line).map(|line| {
                line.block_offset() + dy + line.baseline(shodo::geometry::BaselineKind::Alphabetic)
            }),
            Unit::Inner { baseline, .. } => Some(top + baseline + dy),
            Unit::Edge { .. } | Unit::NestEdge { .. } => None,
            Unit::Block(node) | Unit::Leaf(node, _) => indices
                .get(&node)
                .and_then(|&index| block_box(lines, index, node).first_baseline)
                .map(|baseline| baseline + dy),
        };
        if let Some(baseline) = baseline {
            done.insert(column);
            highest = Some(highest.map_or(baseline, |highest| highest.min(baseline)));
        }
    }
    highest
}

/// The columns of a group of units.
struct PlacedUnits {
    /// The lines of each column, one fragment for each run of lines that no
    /// block interrupts.
    fragments: Vec<MulticolTextFragment>,
    /// Each unit's column, and the offset that takes it there along the
    /// block axis: for a block that the column ends cut, those of its first
    /// piece.
    columns: Vec<(usize, f32)>,
    /// For each block that the column ends cut, the index of its unit and
    /// its pieces: the column of each, and its block offset and size in the
    /// content box.
    pieces: Vec<(usize, Vec<Piece>)>,
    /// The lines of the blocks that hold only lines, one fragment for each
    /// run of them in a column, as for `fragments`, by block.
    inner: Vec<(usize, Vec<MulticolTextFragment>)>,
    height: f32,
    /// Where the columns end along the block axis, in the content box: a
    /// piece of a block that goes on in the next column reaches it.
    column_end: f32,
}

/// A piece of a block that the column ends cut: its column, and its block
/// offset and size in the content box.
type Piece = (usize, f32, f32);

impl PlacedUnits {
    /// The columns that hold a unit or a piece of one.
    fn occupied(&self) -> Vec<usize> {
        let mut columns: Vec<usize> = self.columns.iter().map(|&(column, _)| column).collect();
        for (_, pieces) in &self.pieces {
            columns.extend(pieces.iter().map(|&(column, ..)| column));
        }
        columns
    }
}

/// Where a column starts among the units of a group: the unit it starts
/// with, and the offset of its top in the flow of the group. A column that
/// starts inside a block the column end above it cut `continues` that block.
#[derive(Clone, Copy, Debug)]
struct ColumnStart {
    unit: usize,
    origin: f32,
    continues: bool,
}

/// How far past the end of a column the content in it may reach and still
/// fit: well under the 1/64 px grid of Chromium's layout units, to absorb the
/// rounding of a height that the content divides evenly.
const FIT_TOLERANCE: f32 = 1.0e-3;

/// Place `units` in the columns of `context` from the block offset `y`: in
/// turn, each column as tall as the definite height of a group that fills
/// them, or as short as lets the group fit its columns when it balances. A
/// line or block that does not fit what is left of a column starts the next
/// one, and `orphans` and `widows` hold for each run of lines between the
/// blocks, as for the lines of an anonymous block. A block with nothing in it
/// is cut at the end of the column instead, and goes on in the next, unless
/// it avoids breaks inside it and does not start the column.
fn place_units(
    units: &[(Unit, f32, f32)],
    origin: f32,
    end: f32,
    context: FragmentationContext,
    y: f32,
) -> PlacedUnits {
    let available = context
        .column_count
        .saturating_sub(context.column_index)
        .max(1);
    let height = column_height(units, origin, end, context, available);
    let starts = column_starts(units, origin, height, context);
    let mut fragments: Vec<MulticolTextFragment> = Vec::new();
    let mut columns = Vec::with_capacity(units.len());
    let mut pieces: Vec<(usize, Vec<Piece>)> = Vec::new();
    let mut inner: Vec<(usize, Vec<MulticolTextFragment>)> = Vec::new();
    let mut tallest = 0.0f32;
    for (column, start) in starts.iter().enumerate() {
        let next = starts.get(column + 1);
        let stop = next.map_or(units.len(), |next| next.unit + usize::from(next.continues));
        let column = context.column_index + column;
        let origin = start.origin;
        for (index, &(unit, top, bottom)) in units.iter().enumerate().take(stop).skip(start.unit) {
            let continued = index == start.unit && start.continues;
            let cut = next.filter(|next| next.continues && next.unit == index);
            let piece_top = if continued { origin } else { top };
            let piece_bottom = cut.map_or(bottom, |next| next.origin);
            tallest = tallest.max(piece_bottom - origin);
            if !continued {
                columns.push((column, y - origin));
            }
            if continued || cut.is_some() {
                let piece = (column, y + piece_top - origin, piece_bottom - piece_top);
                match pieces.last_mut() {
                    Some((last, list)) if *last == index => list.push(piece),
                    _ => pieces.push((index, vec![piece])),
                }
            }
            if let Unit::Inner { node, line, .. } = unit {
                let fragment = MulticolTextFragment {
                    line_start: line,
                    line_end: line + 1,
                    fragmentainer: column,
                    x: context.column_offset_x(column),
                    y: y + top - origin,
                };
                match inner.last_mut() {
                    Some((last, runs)) if *last == node => match runs.last_mut() {
                        Some(run) if run.fragmentainer == column => run.line_end = line + 1,
                        _ => runs.push(fragment),
                    },
                    _ => inner.push((node, vec![fragment])),
                }
            }
            let Unit::Line(line) = unit else {
                continue;
            };
            match fragments.last_mut() {
                Some(last)
                    if last.fragmentainer == column
                        && last.line_end == line
                        && index > start.unit
                        && matches!(units[index - 1].0, Unit::Line(_)) =>
                {
                    last.line_end = line + 1;
                }
                _ => fragments.push(MulticolTextFragment {
                    line_start: line,
                    line_end: line + 1,
                    fragmentainer: column,
                    x: context.column_offset_x(column),
                    y: y + top - origin,
                }),
            }
        }
    }
    // The margins below a block that ends the group reach the end of its
    // last column at most.
    if let Some(last) = starts.last() {
        tallest = tallest.max((end - last.origin).min(height));
    }
    // Balanced columns are as tall as the height they balance at.
    if context.column_fill == ColumnFillValue::Balance && height.is_finite() {
        tallest = tallest.max(height);
    }
    PlacedUnits {
        fragments,
        columns,
        pieces,
        inner,
        height: tallest,
        column_end: y + height,
    }
}

/// The height of the columns of `units`, whose content ends at `end`: the
/// definite height of columns that fill in turn, or, for columns that
/// balance, the least height at which the units fit the `available` columns,
/// no taller than a definite height. As in Chromium, balanced columns are at
/// least as tall as an even share of the content, margins below its last
/// block included. Fill with no height puts every unit in the first column.
fn column_height(
    units: &[(Unit, f32, f32)],
    origin: f32,
    end: f32,
    context: FragmentationContext,
    available: usize,
) -> f32 {
    let cap = context.available_height.filter(|height| *height > 0.0);
    if context.column_fill == ColumnFillValue::Auto {
        return cap.unwrap_or(f32::INFINITY);
    }
    let total = end - origin;
    let fits = |height: f32| column_starts(units, origin, height, context).len() <= available;
    let mut high = cap.map_or(total, |cap| cap.min(total));
    // Units that overflow the columns at the cap leave nothing to search. A
    // block that the column ends cut needs no column as tall as itself,
    // unless it avoids breaks inside it: the columns then grow to hold it
    // whole, up to the cap, past which it breaks, as in Chromium.
    let tallest = whole_extents(units).fold(0.0f32, f32::max);
    // Chromium lays out on a grid of 1/64 px, and rounds the share up to it.
    let share = (total / available as f32 * 64.0 - FIT_TOLERANCE).ceil() / 64.0;
    let mut low = if fits(high) {
        tallest.max(share).min(high)
    } else {
        high
    };
    if fits(low) {
        return low;
    }
    for _ in 0..32 {
        if high - low <= 1.0 / 64.0 {
            break;
        }
        let middle = (low + high) * 0.5;
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    // The search stops within 1/64 px above the height the content of the
    // tallest column needs, which is the height it settles on.
    let starts = column_starts(units, origin, high, context);
    // A column that ends in a cut is as tall as the search left it, so the
    // height settles on the lowest 1/64 px step at which the units fit: the
    // first step above `low`, which does not fit, or the one after it, as
    // `high` is less than a step above `low`.
    if starts.iter().any(|start| start.continues) {
        let step = (low * 64.0).floor() / 64.0 + 1.0 / 64.0;
        let settled = [step, step + 1.0 / 64.0]
            .into_iter()
            .find(|&height| fits(height))
            .unwrap_or(high);
        return settled
            .min(cap.unwrap_or(f32::INFINITY))
            .max(share.min(high));
    }
    let needed = starts
        .iter()
        .enumerate()
        .map(|(column, start)| {
            let stop = starts.get(column + 1).map_or(units.len(), |next| next.unit);
            units[stop - 1].2 - start.origin
        })
        .fold(0.0f32, f32::max);
    needed.clamp(share.min(high), high)
}

/// The block size of each of `units` that balanced columns keep whole: a
/// line, a block that moves whole, and a block that avoids breaks inside it,
/// whose lines count as one.
fn whole_extents(units: &[(Unit, f32, f32)]) -> impl Iterator<Item = f32> + '_ {
    let mut avoided: Option<(usize, f32)> = None;
    units
        .iter()
        .filter_map(move |&(unit, top, bottom)| match unit {
            Unit::Leaf(_, false) => None,
            Unit::Inner {
                node, avoid: true, ..
            }
            | Unit::Edge {
                node, avoid: true, ..
            } => {
                let start = match avoided {
                    Some((current, start)) if current == node => start,
                    _ => top,
                };
                avoided = Some((node, start));
                Some(bottom - start)
            }
            _ => {
                avoided = None;
                Some(bottom - top)
            }
        })
}

/// Where each column `height` tall that `units` fill in turn starts. A unit
/// taller than a column takes one of its own, unless it is a block that the
/// column ends cut: each column then ends inside it, and the next goes on
/// with the rest of it, up to [`paragraph_group::MAX_SLICED_PIECES`] columns.
fn column_starts(
    units: &[(Unit, f32, f32)],
    origin: f32,
    height: f32,
    context: FragmentationContext,
) -> Vec<ColumnStart> {
    let runs = line_runs(units);
    let block_starts = block_of_lines_starts(units);
    let mut starts = vec![ColumnStart {
        unit: 0,
        origin,
        continues: false,
    }];
    // The columns the unit `index` went on in after the first.
    let mut cuts = 0;
    let mut index = 0;
    while index < units.len() {
        let current = starts[starts.len() - 1];
        let (unit, top, bottom) = units[index];
        if bottom - current.origin <= height + FIT_TOLERANCE {
            index += 1;
            cuts = 0;
            continue;
        }
        let cut = current.origin + height;
        // A cut needs a little of the block on either side of it. A block
        // that avoids breaks inside it is cut only where it starts the
        // column, and otherwise starts the next one.
        if let Unit::Leaf(_, avoid) = unit
            && (index == current.unit || !avoid)
            && cut - top >= paragraph_group::SLICE_MIN_ROOM
            && bottom - cut > paragraph_group::SLICE_MIN_ROOM
            && cuts + 1 < paragraph_group::MAX_SLICED_PIECES
        {
            starts.push(ColumnStart {
                unit: index,
                origin: cut,
                continues: true,
            });
            cuts += 1;
            continue;
        }
        cuts = 0;
        if index == current.unit {
            index += 1;
            continue;
        }
        // A block that avoids breaks inside it starts the next column, unless
        // it starts this one, where no break before it would help.
        let first_of_avoided = match unit {
            Unit::Inner { avoid: true, .. } | Unit::Edge { avoid: true, .. } => {
                block_starts[index].filter(|&start| start > current.unit)
            }
            _ => None,
        };
        // A break before the first line of a block that would leave the
        // border and padding above it alone at the top of the column helps
        // no more than one before the border and padding would.
        let start = first_of_avoided
            .or_else(|| {
                keep_lines_together(&runs, index, current.unit, unit.keeps(context))
                    .filter(|&start| with_top_edge(units, start) > current.unit)
            })
            .unwrap_or(index);
        let start = edge_pair(units, start, current.unit);
        starts.push(ColumnStart {
            unit: start,
            origin: units[start].1,
            continues: false,
        });
        index = start;
    }
    starts
}

/// Where a break before the unit `start`, in the column that starts at the
/// unit `column_start`, goes once the border and padding of a block keep to
/// the content next to them: a break after those above the content moves
/// before them, and one before those below it moves before the content they
/// follow, unless that leaves the border and padding to start the column,
/// where no earlier break would help. As in Chromium, the `orphans` and
/// `widows` of a block of lines do not move the break again.
fn edge_pair(units: &[(Unit, f32, f32)], mut start: usize, column_start: usize) -> usize {
    loop {
        let before = match units[start].0 {
            Unit::Edge { top: false, .. } | Unit::NestEdge { top: false, .. } => start - 1,
            _ => with_top_edge(units, start),
        };
        if before >= start || before <= column_start {
            return start;
        }
        start = before;
    }
}

/// The unit `start`, or the first of the borders and paddings above it, of
/// the blocks it starts, when it has any.
fn with_top_edge(units: &[(Unit, f32, f32)], mut start: usize) -> usize {
    while start > 0
        && matches!(
            units[start - 1].0,
            Unit::Edge { top: true, .. } | Unit::NestEdge { top: true, .. }
        )
    {
        start -= 1;
    }
    start
}

/// For each of `units`, the index of the first unit of the block of lines it
/// belongs to; `None` for a unit outside such a block.
fn block_of_lines_starts(units: &[(Unit, f32, f32)]) -> Vec<Option<usize>> {
    let mut starts = vec![None; units.len()];
    let mut first = 0;
    for (index, &(unit, _, _)) in units.iter().enumerate() {
        if let Unit::Inner { node, .. } | Unit::Edge { node, .. } = unit {
            if index == 0 || !block_of_lines_unit(units[index - 1].0, node) {
                first = index;
            }
            starts[index] = Some(first);
        }
    }
    starts
}

/// For each of `units`, the run of lines it falls in, as the indices of its
/// first unit and of the unit after it; `None` for a block.
fn line_runs(units: &[(Unit, f32, f32)]) -> Vec<Option<(usize, usize)>> {
    // The run a unit belongs to: the paragraph's own lines, or a block's.
    let run_of = |unit: Unit| match unit {
        Unit::Line(_) => Some(None),
        Unit::Inner { node, .. } => Some(Some(node)),
        Unit::Block(_) | Unit::Leaf(..) | Unit::Edge { .. } | Unit::NestEdge { .. } => None,
    };
    let mut runs = vec![None; units.len()];
    let mut index = 0;
    while index < units.len() {
        let Some(run) = run_of(units[index].0) else {
            index += 1;
            continue;
        };
        let end = (index..units.len())
            .find(|&at| run_of(units[at].0) != Some(run))
            .unwrap_or(units.len());
        runs[index..end].fill(Some((index, end)));
        index = end;
    }
    runs
}

/// Where a break before the unit `index` moves to keep `orphans` lines before
/// it in the column that starts at `column_start`, and `widows` after it, in
/// the run of lines it falls in, as `runs` gives them: earlier in the run, or
/// before the run when the run cannot keep both. `None` when the break does
/// not fall between two lines.
fn keep_lines_together(
    runs: &[Option<(usize, usize)>],
    index: usize,
    column_start: usize,
    (orphans, widows): (usize, usize),
) -> Option<usize> {
    let (run_start, run_end) = runs.get(index).copied().flatten()?;
    if run_start == index {
        return None;
    }
    let mut start = index;
    let after = run_end - start;
    if after < widows {
        start = start.saturating_sub(widows - after).max(run_start);
    }
    if start.saturating_sub(run_start.max(column_start)) < orphans {
        start = run_start;
    }
    Some(start)
}

/// Move the blocks among `units` to the columns `placed` gives them, and
/// record a fragment for each piece of a block that the column ends cut.
fn move_blocks(
    tree: &mut LayoutSession<'_>,
    units: &[(Unit, f32, f32)],
    nests: &[Nest],
    placed: &PlacedUnits,
    context: FragmentationContext,
) {
    for (&(unit, _, _), &(column, dy)) in units.iter().zip(&placed.columns) {
        if let Some(node) = unit.block() {
            let mut layout = tree.nodes[node].layout;
            layout.location.x += context.column_offset_x(column);
            layout.location.y += dy;
            tree.set_unrounded_layout(NodeId::from(node), &layout);
            // The pieces of an earlier layout no longer apply.
            if matches!(unit, Unit::Leaf(..)) {
                tree.fragment_tree.retire_previous_roots(node);
            }
        }
    }
    for (index, pieces) in &placed.pieces {
        if let Some(node) = units[*index].0.block() {
            let _ = record_pieces(tree, node, pieces, None, None, context);
        }
    }
    let held = held_blocks(nests, placed);
    let mut line_pieces = std::collections::HashMap::new();
    let _ = move_line_blocks(tree, units, placed, context, (&held, &mut line_pieces));
    move_nests(tree, nests, placed, context);
    record_nests(tree, units, nests, placed, line_pieces, context);
}

/// The blocks in each tree of `nests` that `placed` puts in more than one
/// column: the pieces of the blocks in it each stand in a piece of the block
/// that holds them, so that each piece of a block paints the part of what it
/// holds that its column holds, as in Chromium.
fn held_blocks(nests: &[Nest], placed: &PlacedUnits) -> std::collections::HashSet<usize> {
    let mut held = std::collections::HashSet::new();
    for (index, nest) in nests.iter().enumerate() {
        if nest.parent.is_some() || !spans_columns(nest, placed) {
            continue;
        }
        for inner in nests[index..]
            .iter()
            .take_while(|inner| inner.first < nest.end || inner.node == nest.node)
        {
            held.insert(inner.node);
            held.extend(inner.blocks_of_lines.iter().map(|&(block, _)| block));
        }
    }
    held
}

/// Whether `placed` puts the units of `nest` in more than one column.
fn spans_columns(nest: &Nest, placed: &PlacedUnits) -> bool {
    let columns = &placed.columns[nest.first..nest.end];
    columns.iter().any(|&(column, _)| column != columns[0].0)
}

/// The pieces of `nest`, a block that `placed` puts in more than one column
/// with what it holds: one in each column that holds a unit of it, from the
/// top of the block, or of the column, to the end of the column, and in its
/// last column to the end of the block, as in Chromium. A piece followed only
/// by the borders and padding below the blocks ends with its content.
fn nest_pieces(nest: &Nest, units: &[(Unit, f32, f32)], placed: &PlacedUnits) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut content_end = 0.0f32;
    for (&(unit, top, bottom), &(column, dy)) in units[nest.first..nest.end]
        .iter()
        .zip(&placed.columns[nest.first..nest.end])
    {
        if pieces.last().is_some_and(|piece| piece.0 == column) {
            content_end = bottom + dy;
            continue;
        }
        let start = if pieces.is_empty() {
            nest.top + dy
        } else {
            top + dy
        };
        let edge_only = matches!(
            unit,
            Unit::Edge { top: false, .. } | Unit::NestEdge { top: false, .. }
        );
        if let Some(piece) = pieces.last_mut() {
            let end = if edge_only {
                content_end
            } else {
                placed.column_end
            };
            piece.2 = end - piece.1;
        }
        pieces.push((column, start, 0.0));
        content_end = bottom + dy;
    }
    if let (Some(piece), Some(&(_, dy))) = (pieces.last_mut(), placed.columns[..nest.end].last()) {
        piece.2 = nest.top + nest.height + dy - piece.1;
    }
    pieces
}

/// Record the pieces of the blocks in each tree of `nests` that `placed`
/// puts in more than one column, each in the piece of the block that holds
/// it in its column, and those of their blocks of lines, `line_pieces`.
fn record_nests(
    tree: &mut LayoutSession<'_>,
    units: &[(Unit, f32, f32)],
    nests: &[Nest],
    placed: &PlacedUnits,
    mut line_pieces: std::collections::HashMap<usize, LinePieces>,
    context: FragmentationContext,
) {
    if line_pieces.is_empty() {
        return;
    }
    // The pieces of each block of the trees recorded so far, and their
    // fragments: none for a block whose pieces the fragment tree had no room
    // for, which paints whole, and whose blocks then record their pieces as
    // if it were not there.
    type Recorded = Option<(Vec<Piece>, Vec<usize>)>;
    let mut recorded: std::collections::HashMap<usize, Recorded> = std::collections::HashMap::new();
    for nest in nests {
        // A tree of blocks in one column paints as one.
        let parent = match nest.parent {
            None if spans_columns(nest, placed) => None,
            Some(parent) if recorded.contains_key(&parent) => recorded[&parent].as_ref(),
            _ => continue,
        };
        let pieces = nest_pieces(nest, units, placed);
        let parent = parent.map(|(pieces, records)| ParentPieces {
            pieces,
            records,
            place: nest.place,
        });
        let records = record_pieces(tree, nest.node, &pieces, Some(&[]), parent, context);
        let held = nest
            .blocks_of_lines
            .iter()
            .filter_map(|&(block, place)| Some((line_pieces.remove(&block)?, place)));
        for (entry, place) in held.collect::<Vec<_>>() {
            let parent = records.as_deref().map(|records| ParentPieces {
                pieces: &pieces,
                records,
                place,
            });
            entry.record(tree, parent, context);
        }
        recorded.insert(nest.node, records.map(|records| (pieces, records)));
    }
}

/// Move each block of `nests` to the column of its first unit, where its
/// first piece stands, if it has pieces. [`move_line_blocks`] moved
/// the blocks of lines inside it as if they stood in the container, so each
/// goes back by what moved the block that holds it, which it stands in.
fn move_nests(
    tree: &mut LayoutSession<'_>,
    nests: &[Nest],
    placed: &PlacedUnits,
    context: FragmentationContext,
) {
    let shift = |nest: &Nest| {
        placed
            .columns
            .get(nest.first)
            .map_or((0.0, 0.0), |&(column, dy)| {
                (context.column_offset_x(column), dy)
            })
    };
    let shifts: std::collections::HashMap<usize, (f32, f32)> =
        nests.iter().map(|nest| (nest.node, shift(nest))).collect();
    for nest in nests {
        // The pieces an earlier layout recorded for a tree of blocks, and
        // those of the blocks in it, no longer apply.
        if nest.parent.is_none() {
            tree.fragment_tree.retire_previous_roots(nest.node);
        }
        let (x, y) = shifts[&nest.node];
        let (parent_x, parent_y) = nest
            .parent
            .and_then(|parent| shifts.get(&parent).copied())
            .unwrap_or((0.0, 0.0));
        let mut layout = tree.nodes[nest.node].layout;
        layout.location.x += x - parent_x;
        layout.location.y += y - parent_y;
        tree.set_unrounded_layout(NodeId::from(nest.node), &layout);
        for &(block, _) in &nest.blocks_of_lines {
            let mut layout = tree.nodes[block].layout;
            layout.location.x -= x;
            layout.location.y -= y;
            tree.set_unrounded_layout(NodeId::from(block), &layout);
        }
    }
}

/// Move each block that holds only lines to the column of its first unit, the
/// border and padding above its lines or its first line, and give its lines
/// the columns `placed` gives them, from its content box: those of a run past
/// its first column at the offset of its column, and as far down as the run
/// starts there. A block whose units reach more than one column has a piece
/// in each, from the top of the block or of its first unit there to the end
/// of the column, or, in its last column, of the block, as in Chromium. A
/// piece followed only by the border and padding below the lines ends with
/// its last line. The pieces of a block among `held`, which stands in a
/// block whose pieces hold its own, go to `out` instead of the fragment tree,
/// even when there is only one. `None` when the columns of `placed` run out
/// of lines.
fn move_line_blocks(
    tree: &mut LayoutSession<'_>,
    units: &[(Unit, f32, f32)],
    placed: &PlacedUnits,
    context: FragmentationContext,
    (held, out): (
        &std::collections::HashSet<usize>,
        &mut std::collections::HashMap<usize, LinePieces>,
    ),
) -> Option<()> {
    let mut runs = placed.inner.iter();
    let mut index = 0;
    while index < units.len() {
        let node = match units[index].0 {
            Unit::Inner { node, .. } | Unit::Edge { node, .. } => node,
            _ => {
                index += 1;
                continue;
            }
        };
        let stop = (index..units.len())
            .find(|&at| !block_of_lines_unit(units[at].0, node))
            .unwrap_or(units.len());
        let (column, dy) = placed.columns[index];
        let mut layout = tree.nodes[node].layout;
        layout.location.x += context.column_offset_x(column);
        layout.location.y += dy;
        tree.set_unrounded_layout(NodeId::from(node), &layout);
        // The pieces of an earlier layout, and the columns its lines took,
        // no longer apply.
        tree.fragment_tree.retire_previous_roots(node);
        forget_columns(tree, node);
        // The top of the block's border box and of its content box, in the
        // content box of the container.
        let border_top = match units[index].0 {
            // With no border or padding above them, the content box starts
            // the block, above the offset of its first line.
            Unit::Inner { offset, .. } => units[index].1 - offset,
            _ => units[index].1,
        } + dy;
        let content_top = border_top + layout.border.top + layout.padding.top;
        let origin_x = context.column_offset_x(column);
        let (_, fragments) = runs.next()?;
        let mut pieces: Vec<Piece> = Vec::new();
        for (at, (&(_, top, bottom), &(column, dy))) in units[index..stop]
            .iter()
            .zip(&placed.columns[index..stop])
            .enumerate()
        {
            let (top, bottom) = (top + dy, bottom + dy);
            match pieces.last_mut() {
                Some(piece) if piece.0 == column => piece.2 = bottom - piece.1,
                _ => {
                    // The piece before goes on to the end of its column,
                    // unless only the border and padding below the lines
                    // follow it, as in Chromium.
                    let edge_only = matches!(units[index + at].0, Unit::Edge { top: false, .. });
                    if let Some(piece) = pieces.last_mut()
                        && !edge_only
                    {
                        piece.2 = piece.2.max(placed.column_end - piece.1);
                    }
                    let start = if at == 0 { border_top } else { top };
                    pieces.push((column, start, bottom - start));
                }
            }
        }
        index = stop;
        if pieces.len() < 2 && !held.contains(&node) {
            continue;
        }
        let fragments: Vec<_> = fragments
            .iter()
            .map(|fragment| MulticolTextFragment {
                x: fragment.x - origin_x,
                y: fragment.y - content_top,
                ..*fragment
            })
            .collect();
        // The lines each piece paints: none for a piece that holds only the
        // border and padding above or below them.
        let mut painted_lines = Vec::with_capacity(pieces.len());
        let mut runs_left = fragments.iter().peekable();
        let mut line_end = 0;
        for &(column, ..) in &pieces {
            let run = runs_left
                .next_if(|run| run.fragmentainer == column)
                .copied()
                .unwrap_or(MulticolTextFragment {
                    line_start: line_end,
                    line_end,
                    fragmentainer: column,
                    x: 0.0,
                    y: 0.0,
                });
            line_end = run.line_end;
            painted_lines.push(run);
        }
        let block = LinePieces {
            node,
            pieces,
            painted_lines,
            fragments,
        };
        if held.contains(&node) {
            out.insert(node, block);
        } else {
            block.record(tree, None, context);
        }
    }
    Some(())
}

/// The pieces of a block of lines, the lines each of them paints, and the
/// columns of its lines from its content box.
struct LinePieces {
    node: usize,
    pieces: Vec<Piece>,
    painted_lines: Vec<MulticolTextFragment>,
    fragments: Vec<MulticolTextFragment>,
}

impl LinePieces {
    /// Record the pieces, in the pieces of the block that holds the block
    /// when `parent` names them (see [`record_pieces`]), and give the block
    /// its columns. A block whose pieces the fragment tree has no room for
    /// paints whole where it stands, with its lines.
    fn record(
        self,
        tree: &mut LayoutSession<'_>,
        parent: Option<ParentPieces<'_>>,
        context: FragmentationContext,
    ) {
        if record_pieces(
            tree,
            self.node,
            &self.pieces,
            Some(&self.painted_lines),
            parent,
            context,
        )
        .is_some()
            && let Some(root) = tree.nodes[self.node].ifc.as_mut()
        {
            root.multicol_fragments = Some(self.fragments);
            root.multicol_fragment_origins_recorded = true;
        }
    }
}

/// Whether `unit` is a line of the block of lines `node`, or its border and
/// padding above or below them.
fn block_of_lines_unit(unit: Unit, node: usize) -> bool {
    matches!(unit, Unit::Inner { node: other, .. } | Unit::Edge { node: other, .. } if other == node)
}

/// Forget the columns that an earlier layout put the lines of the block
/// `node` in.
fn forget_columns(tree: &mut LayoutSession<'_>, node: usize) {
    if let Some(root) = tree.nodes[node].ifc.as_mut() {
        root.set_column_placement(None, Vec::new());
        root.multicol_fragment_origins_recorded = false;
    }
}

/// Record a fragment for each of the `pieces` of the block `node`, which
/// stands where the first one is: each piece is as tall as the part of the
/// block its column holds. A block with nothing in it, `None` for `lines`,
/// that slices its borders and padding paints whole in each piece instead,
/// moved up by what the pieces before it took, and the column clips it. A
/// block whose content its pieces share, the lines each piece paints, or none
/// for a block of blocks, paints each piece that slices them as a box of its
/// own, with the border and padding above its content beyond the top of
/// every piece but the first, and the border below it beyond the bottom of
/// every piece but the last, where the column cuts them off.
fn record_pieces(
    tree: &mut LayoutSession<'_>,
    node: usize,
    pieces: &[Piece],
    lines: Option<&[MulticolTextFragment]>,
    parent: Option<ParentPieces<'_>>,
    context: FragmentationContext,
) -> Option<Vec<usize>> {
    let (first_column, first_y, _) = *pieces.first()?;
    // Without room for all its pieces, the block paints whole where it
    // stands.
    let over = tree.fragment_tree.fragments.len() + pieces.len() > tree.fragment_tree.limit;
    tree.fragment_tree.limit_exceeded |= over;
    (!over).then_some(())?;
    let layout = tree.nodes[node].layout;
    let sliced = lineless::slices_decorations(tree, node);
    let (whole, edges) = if lines.is_none() {
        (sliced.then_some(layout.size.height), None)
    } else {
        // The lines of a piece start below its border and padding, so a
        // piece that goes on from the column before starts above its column
        // by those above the lines. Below its lines, only a border would
        // show at the end of the column: the padding is as blank as the rest
        // of the piece.
        let above = layout.border.top + layout.padding.top;
        let below = layout.border.bottom;
        (None, sliced.then_some((above, below)))
    };
    let insets =
        layout.border.top + layout.padding.top + layout.border.bottom + layout.padding.bottom;
    let last = pieces.len() - 1;
    let mut taken = 0.0f32;
    let mut records = Vec::with_capacity(pieces.len());
    for (index, &(column, top, height)) in pieces.iter().enumerate() {
        // A piece stands in the piece of the block that holds it in its
        // column, or else from the first piece, which stands where the block
        // does.
        let (record, x, y) = match &parent {
            Some(parent) => {
                let at = parent.pieces.iter().position(|piece| piece.0 == column)?;
                let record = parent.records[at];
                // A piece of the holding block after its first paints its
                // border and padding above its top, where its fragment
                // starts.
                let holder = tree.fragment_tree.fragments[record].node_id;
                let above = if at > 0 && lineless::slices_decorations(tree, holder) {
                    let layout = &tree.nodes[holder].layout;
                    layout.border.top + layout.padding.top
                } else {
                    0.0
                };
                let y = top - parent.pieces[at].1 + parent.place.relative_y + above;
                (Some(record), parent.place.x, y)
            }
            None => (
                None,
                context.column_offset_x(column) - context.column_offset_x(first_column),
                top - first_y,
            ),
        };
        let rect = crate::fragment::FragmentRect {
            x,
            y,
            width: layout.size.width,
            height,
        };
        let (painted, clip) = match edges {
            Some((above, below)) => {
                let above = if index > 0 { above } else { 0.0 };
                let below = if index < last { below } else { 0.0 };
                let painted = crate::fragment::FragmentRect {
                    y: rect.y - above,
                    height: rect.height + above + below,
                    ..rect
                };
                // The column cuts the piece only where it paints beyond its
                // part of the block, so the ink of its lines stays whole
                // elsewhere, as in Chromium.
                let open = |cut: bool| {
                    if cut {
                        0.0
                    } else {
                        paragraph_group::BLOCK_INK_REACH
                    }
                };
                // A box paints at least as tall as its border and padding,
                // which a piece shorter than them would paint past its end.
                let cut_below = below > 0.0 || index < last && insets > painted.height;
                let (open_above, open_below) = (open(above > 0.0), open(cut_below));
                let window = crate::fragment::FragmentRect {
                    y: rect.y - open_above,
                    height: rect.height + open_above + open_below,
                    ..rect
                };
                // It cuts only the box's own decorations: the ink of what
                // the piece holds shows past it, as in Chromium.
                let clip =
                    (above > 0.0 || cut_below).then(|| paragraph_group::decoration_clip(window));
                (painted, clip)
            }
            None => (
                lineless::sliced_rect(rect, whole.map(|height| (taken, height))),
                // Only a piece that paints the whole box needs the column to
                // cut it; the others are as tall as their part of it.
                whole.map(|_| paragraph_group::inline_open_clip(rect)),
            ),
        };
        let fragment = crate::fragment::LayoutFragment {
            node_id: node,
            parent: record,
            fragmentainer: column,
            rect: painted,
            fragmentainer_clip: clip,
            fragment_index: index,
            fragment_count: pieces.len(),
            // A piece of a block of lines paints the ones its column holds.
            line_start: lines
                .and_then(|lines| lines.get(index))
                .map(|run| run.line_start),
            line_end: lines
                .and_then(|lines| lines.get(index))
                .map(|run| run.line_end),
        };
        records.push(tree.fragment_tree.try_push(fragment)?);
        taken += height;
    }
    Some(records)
}

/// The pieces of the block that holds a block whose pieces are recorded, the
/// fragments recorded for them, and where the block stands in it.
#[derive(Clone, Copy)]
struct ParentPieces<'a> {
    pieces: &'a [Piece],
    records: &'a [usize],
    place: InParent,
}
