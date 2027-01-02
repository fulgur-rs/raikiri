use super::*;
use raikiri_style::property::BreakInside;
use std::collections::{HashMap, HashSet};

type Measurement = (usize, LayoutOutput, BoxLayout, f32, f32, f32);

pub(super) struct Group {
    /// One entry per paragraph visited, from the chunk's first paragraph.
    pub(super) placements: Vec<Option<Placement>>,
    pub(super) height: f32,
    /// The flow the placements follow when wrappers joined it; without one,
    /// they follow the entries the group was planned from.
    pub(super) flow: Option<Flow>,
}

#[derive(Clone)]
pub(super) struct Placement {
    pub(super) first_column: usize,
    pub(super) first_y: f32,
    pub(super) first_height: f32,
    pub(super) last_column: usize,
    pub(super) last_y: f32,
    pub(super) fragments: Vec<MulticolTextFragment>,
    /// The column and block offset the flow had reached before the entry and
    /// the margins above it: for the entry that ends a wrapper, where the
    /// wrapper's border box ends.
    pub(super) entry_column: usize,
    pub(super) entry_y: f32,
    /// Whether the entry is a box with no lines that the column ends slice:
    /// each piece but the last fills its column to the end.
    pub(super) sliced: bool,
    /// Whether the entry is the padding below the last box of a wrapper,
    /// which went whole to the next column, as the rest of its column was
    /// too short for it.
    pub(super) moved_whole: bool,
    /// For a wrapper whose padding below its last box went whole to a later
    /// column, the column and block offset where its content ends: its piece
    /// in that column ends there.
    pub(super) content_end: Option<(usize, f32)>,
    /// For a wrapper whose boxes overflow its height into columns past the
    /// one it ends in, the last column they reach: it has a piece with no
    /// height in each of those columns, which holds what it has there.
    pub(super) overflow_column: Option<usize>,
}

impl Group {
    /// The placement of the `entry`th of the entries the group was planned
    /// from. A wrapper whose boxes joined the flow is placed from the top of
    /// its first box to the end of its last.
    pub(super) fn placement_of(&self, entry: usize) -> Option<Placement> {
        match &self.flow {
            None => self.placements.get(entry)?.clone(),
            Some(flow) => self.flow_placement(flow, *flow.direct.get(entry)?),
        }
    }

    /// Whether the `entry`th of the entries the group was planned from is a
    /// wrapper whose boxes joined the flow.
    pub(super) fn wraps(&self, entry: usize) -> bool {
        self.flow.as_ref().is_some_and(|flow| {
            flow.direct
                .get(entry)
                .is_some_and(|&index| matches!(flow.roles[index], Role::Open(_)))
        })
    }

    fn flow_placement(&self, flow: &Flow, index: usize) -> Option<Placement> {
        let Role::Open(close) = flow.roles[index] else {
            return self.placements.get(index)?.clone();
        };
        let start = self.placements.get(index)?.as_ref()?;
        let end = self.placements.get(close)?.as_ref()?;
        let padded_start = start.sliced;
        // The margins of the wrapper and of its first box adjoin, so its
        // border box starts where that box does, unless padding above the box
        // keeps them apart: then it starts where the padding does. The first
        // box may be a wrapper inside whose own padding starts it.
        let first = if padded_start {
            start
        } else {
            (index + 1..close)
                .find_map(|inner| {
                    let placement = self.placements.get(inner)?.as_ref()?;
                    match flow.roles[inner] {
                        Role::Box => Some(placement),
                        Role::Open(_) if placement.sliced => Some(placement),
                        _ => None,
                    }
                })
                .unwrap_or(start)
        };
        let (end_column, end_y) = Self::border_box_end(end, flow.entries[close].4);
        // A wrapper that runs into a later column reaches the end of the ones
        // it leaves, as a paragraph broken there does.
        // One whose padding below went whole to a later column ends in the
        // column it leaves where its content does (Chromium).
        // So does one whose last box is cut where its content ends, its own
        // padding and border below going on alone to the next column.
        let last_box_ends_early = (index + 1..close)
            .rev()
            .find(|&inner| flow.roles[inner] == Role::Box)
            .and_then(|inner| self.placements.get(inner)?.as_ref())
            .filter(|last| last.sliced && last.fragments.len() > 1)
            .map(|last| (last.first_column, last.first_y + last.first_height))
            .filter(|&(_, y)| y < self.height - f32::EPSILON);
        let content_end = end
            .moved_whole
            .then_some((end.entry_column, end.entry_y))
            .or(last_box_ends_early);
        let padding_moved = content_end.is_some_and(|(column, _)| column == first.first_column);
        let first_height = if end_column == first.first_column {
            end_y - first.first_y
        } else if padding_moved {
            content_end.map_or(0.0, |(_, y)| y) - first.first_y
        } else {
            self.height - first.first_y
        };
        // Boxes that overflow the height of the wrapper can reach columns
        // past the one it ends in.
        let overflow_column = (index + 1..close)
            .filter_map(|inner| self.placements.get(inner)?.as_ref())
            .map(|inner| inner.last_column)
            .max()
            .filter(|&column| column > end_column);
        Some(Placement {
            first_column: first.first_column,
            first_y: first.first_y,
            first_height: first_height.max(0.0),
            last_column: end.last_column,
            last_y: end.last_y,
            fragments: Vec::new(),
            entry_column: start.entry_column,
            entry_y: start.entry_y,
            sliced: false,
            moved_whole: false,
            content_end,
            overflow_column,
        })
    }

    /// The column and the block offset in it where the border box of a
    /// wrapper ends, from `end`, the placement of the entry that ends it: where
    /// the padding or border below its last box does, or where that box does
    /// when it has none.
    fn border_box_end(end: &Placement, margin_bottom: f32) -> (usize, f32) {
        if end.sliced && end.last_column != end.first_column {
            // The end of a wrapper that a column end cuts, as the room that
            // its height leaves below its boxes is, ends in the last column
            // its pieces reach, above the margin below it.
            (end.last_column, end.last_y - margin_bottom)
        } else if end.sliced {
            (end.last_column, end.first_y + end.first_height)
        } else {
            (end.entry_column, end.entry_y)
        }
    }

    /// Where the border box of the wrapper that the `entry`th entry the group
    /// was planned from is ends: its column and the block offset in it.
    /// `None` for an entry that is not such a wrapper.
    pub(super) fn wrapper_end(&self, entry: usize) -> Option<(usize, f32)> {
        let flow = self.flow.as_ref()?;
        self.end_of(flow, *flow.direct.get(entry)?)
    }

    fn end_of(&self, flow: &Flow, index: usize) -> Option<(usize, f32)> {
        let Role::Open(close) = flow.roles[index] else {
            return None;
        };
        Some(Self::border_box_end(
            self.placements.get(close)?.as_ref()?,
            flow.entries[close].4,
        ))
    }

    /// The boxes and wrappers inside the wrapper that the `entry`th entry the
    /// group was planned from is, wrappers before what they hold, with their
    /// placements and those of the wrappers holding them.
    pub(super) fn wrapped(&self, entry: usize) -> Vec<Wrapped> {
        self.try_wrapped(entry).unwrap_or_default()
    }

    fn try_wrapped(&self, entry: usize) -> Option<Vec<Wrapped>> {
        let flow = self.flow.as_ref()?;
        let open = *flow.direct.get(entry)?;
        let Role::Open(close) = flow.roles[open] else {
            return None;
        };
        let mut wrappers = HashMap::from([(open, self.flow_placement(flow, open)?)]);
        let mut boxes = Vec::new();
        for index in open + 1..close {
            if flow.roles[index] == Role::Close {
                continue;
            }
            // Every box inside a wrapper has its wrapper placed before it.
            let parent_index = flow.parents[index].unwrap_or(open);
            let parent = wrappers.get(&parent_index)?.clone();
            // Source white space has no box to place.
            let Some(placement) = self.flow_placement(flow, index) else {
                continue;
            };
            if matches!(flow.roles[index], Role::Open(_)) {
                wrappers.insert(index, placement.clone());
            }
            boxes.push(Wrapped {
                node: flow.entries[index].0,
                end: self.end_of(flow, index),
                placement,
                parent_node: flow.entries[parent_index].0,
                parent,
            });
        }
        Some(boxes)
    }
}

/// A box inside a wrapper whose boxes joined the flow of the columns.
pub(super) struct Wrapped {
    pub(super) node: usize,
    pub(super) placement: Placement,
    /// For a wrapper, where its border box ends (see [`Group::wrapper_end`]).
    pub(super) end: Option<(usize, f32)>,
    /// The wrapper that holds the box, and its placement.
    pub(super) parent_node: usize,
    pub(super) parent: Placement,
}

/// What an entry of a flow stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// A box the columns place: a paragraph, an empty box or a box they hold
    /// whole.
    Box,
    /// The start of a wrapper whose boxes join the flow, with the margin above
    /// it and the padding and border above its first box. Its value is the index of the
    /// entry that ends the wrapper.
    Open(usize),
    /// The end of a wrapper, with the padding and border below its last box
    /// and the margin below it.
    Close,
}

/// The entries of a group with the boxes of its wrappers in their place, in
/// the order the columns take them.
///
/// A wrapper is a block that holds only blocks and leaves nothing of its own
/// to break but its edges (see [`is_flow_wrapper`]), so its boxes break
/// between the columns as the container's own do, and it has a piece in each
/// column it reaches. Its start and end stand in the flow as boxes that take
/// only the padding and border above its first box and below its last, which
/// a column end cuts; where it has none, its margins adjoin those of those
/// boxes and collapse through them.
pub(super) struct Flow {
    entries: Vec<Measurement>,
    roles: Vec<Role>,
    /// For each entry, the index of the entry that starts the wrapper holding
    /// it, if a wrapper does.
    parents: Vec<Option<usize>>,
    /// For each entry the flow was made from, its index in the flow.
    direct: Vec<usize>,
    /// For each entry, how far right of the container's column the content
    /// box of the wrapper holding it starts.
    insets: Vec<f32>,
    /// For the entry that ends a wrapper with a height of its own (see
    /// [`takes_height_of_its_own`]), that height; `None` for every other
    /// entry.
    tails: Vec<Option<OwnHeight>>,
}

/// How deep wrappers may nest in a flow. Deeper ones keep the other
/// strategies.
const MAX_WRAPPER_DEPTH: usize = 32;

impl Flow {
    /// The flow of `entries` with no wrapper joining it.
    fn plain(entries: &[Measurement]) -> Self {
        Self {
            entries: entries.to_vec(),
            roles: vec![Role::Box; entries.len()],
            parents: vec![None; entries.len()],
            direct: (0..entries.len()).collect(),
            insets: vec![0.0; entries.len()],
            tails: vec![None; entries.len()],
        }
    }

    fn has_wrappers(&self) -> bool {
        self.entries.len() != self.direct.len()
    }

    /// The flow of `entries`, or `None` when no wrapper joins it, or when one
    /// nests too deep. Without `pieces`, for the page stream, a wrapper may
    /// force a column break before or after itself, and the paragraphs
    /// inside it may have padding or border above or below their lines.
    fn of(tree: &LayoutSession<'_>, entries: &[Measurement], pieces: bool) -> Option<Self> {
        let mut flow = Self {
            entries: Vec::with_capacity(entries.len()),
            roles: Vec::with_capacity(entries.len()),
            parents: Vec::with_capacity(entries.len()),
            direct: Vec::with_capacity(entries.len()),
            insets: Vec::with_capacity(entries.len()),
            tails: Vec::with_capacity(entries.len()),
        };
        for entry in entries {
            flow.direct.push(flow.entries.len());
            flow.push(tree, entry.clone(), None, 0.0, 0, pieces)?;
        }
        flow.roles
            .iter()
            .any(|role| matches!(role, Role::Open(_)))
            .then_some(flow)
    }

    fn push(
        &mut self,
        tree: &LayoutSession<'_>,
        entry: Measurement,
        parent: Option<usize>,
        inset: f32,
        depth: usize,
        pieces: bool,
    ) -> Option<()> {
        let id = entry.0;
        // A `flow-root` box of the container's own that holds one row of
        // lines has nowhere to break, so it goes whole to a column (see
        // `holds_one_row_of_lines`). Its lines are known only once it is laid
        // out at the column width, as the entries are. Inside a wrapper, its
        // one row goes to one column as a wrapper.
        // The page stream, which passes no `pieces`, starts a column at a
        // forced break before or after a wrapper. It takes such a box as a
        // wrapper too, whose one row its column ends move whole, so that the
        // box fills the columns of each page in turn with the rest.
        let wrapper = flow_wrapper(tree, id, !pieces)
            && !(pieces
                && parent.is_none()
                && layout_node(tree, id).display() == DisplayValue::FlowRoot
                && holds_one_row_of_lines(tree, id));
        // A wrapper with a height of its own that the flow cannot model
        // stands in it as a box, as it did before such wrappers joined it.
        let own = (wrapper && !height_follows_content(tree, id))
            .then(|| own_height(tree, id, &entry.2, self.entries.len()));
        if !wrapper || own.is_some_and(|own| own.is_none()) {
            // Inside a wrapper, the flow takes paragraphs whose pieces hold
            // nothing but lines, between no padding or border, sized boxes
            // with no lines, and white space; the pieces are recorded without
            // the boxes of the lines. The page stream also takes paragraphs
            // with padding or border above or below their lines, which it
            // slices where a column ends.
            if parent.is_some() && !wrapped_box(tree, id, !pieces) {
                return None;
            }
            self.entries.push(entry);
            self.roles.push(Role::Box);
            self.parents.push(parent);
            self.insets.push(inset);
            self.tails.push(None);
            return Some(());
        }
        if depth >= MAX_WRAPPER_DEPTH {
            return None;
        }
        let open = self.entries.len();
        let (_, ref output, layout, margin_top, margin_bottom, _) = entry;
        self.entries
            .push((id, output.clone(), layout, margin_top, 0.0, margin_top));
        self.roles.push(Role::Open(open));
        self.parents.push(parent);
        self.insets.push(inset);
        self.tails.push(None);
        let content_inset = inset + layout.margin.left + layout.border.left + layout.padding.left;
        for child in flow_children(tree, id) {
            let node = &tree.nodes[child];
            if !node.is_in_document() || node.is_display_none() {
                continue;
            }
            let layout = node.layout;
            let measurement = (
                child,
                LayoutOutput::from_outer_size(layout.size),
                layout,
                layout.margin.top,
                layout.margin.bottom,
                layout.margin.top + layout.size.height + layout.margin.bottom,
            );
            self.push(
                tree,
                measurement,
                Some(open),
                content_inset,
                depth + 1,
                pieces,
            )?;
        }
        let close = self.entries.len();
        let tail = own.flatten();
        self.roles[open] = Role::Open(close);
        self.entries.push((
            id,
            output.clone(),
            layout,
            0.0,
            margin_bottom,
            margin_bottom,
        ));
        self.roles.push(Role::Close);
        self.parents.push(parent);
        self.insets.push(inset);
        self.tails.push(tail);
        Some(())
    }
}

/// The height of the wrapper `id`, laid out as `layout`, whose start will be
/// the entry `open` of the flow, as the columns take it.
///
/// A box with a height of its own keeps the bottom margin of its last box
/// apart from its own (CSS 2, 8.3.1), so that margin is part of its content.
/// A `min-height` or `max-height` that does not bind, or a height that
/// computes to `auto`, leaves the wrapper as tall as its boxes, which collapse
/// their margins through it as those of a wrapper with no height of its own
/// do (Chromium; see [`OwnHeight::follows_content`]). Boxes that reach past
/// the height go on into later columns while what follows the wrapper starts
/// where it ends. `None` when the geometry of the wrapper is not finite.
fn own_height(
    tree: &LayoutSession<'_>,
    id: usize,
    layout: &BoxLayout,
    open: usize,
) -> Option<OwnHeight> {
    let (before, after) = block_edges(layout);
    let children: Vec<usize> = flow_children(tree, id)
        .into_iter()
        .filter(|&child| {
            let node = &tree.nodes[child];
            node.is_in_document() && !node.is_display_none() && node.kind() == NodeKind::Element
        })
        .collect();
    // Layout leaves the offset of a `position: relative` box to the painter,
    // so where the boxes are is where block flow put them.
    let children: Vec<BoxLayout> = children
        .into_iter()
        .map(|child| tree.nodes[child].layout)
        .collect();
    // Without padding or border above its first box, the top margin of that
    // box collapses through the wrapper's (CSS 2, 8.3.1), so in the columns
    // the wrapper's border box starts where that box does, and its height
    // is counted from there (Chromium).
    let start = if before > 0.0 || starts_formatting_context(layout_node(tree, id)) {
        0.0
    } else {
        children
            .iter()
            .map(|child| child.location.y)
            .reduce(f32::min)
            .unwrap_or(0.0)
    };
    let end_of = |margins: bool| {
        children
            .iter()
            .map(|child| {
                let margin = if margins { child.margin.bottom } else { 0.0 };
                child.location.y + child.size.height + margin
            })
            .fold(before, f32::max)
            - start
    };
    let room = layout.size.height - after;
    // A height that computes to `auto`, as a percentage of an indefinite one
    // does, and a minimum or maximum that does not bind leave the wrapper
    // as tall as its boxes.
    if (room - end_of(false)).abs() <= SLICE_MIN_ROOM && computes_to_auto_height(tree, id) {
        return Some(OwnHeight {
            open,
            height: layout.size.height,
            tail: 0.0,
            end: after,
            truncated: 0.0,
            follows_content: true,
        });
    }
    // Boxes that reach past the height overflow it, and go on into later
    // columns while what follows the wrapper starts where its height ends.
    // A bottom margin that reaches past it is truncated: the wrapper still
    // ends at its height (Chromium).
    let tail = room - end_of(true);
    let truncated = end_of(true) - end_of(false).max(room);
    tail.is_finite().then_some(OwnHeight {
        open,
        height: layout.size.height,
        tail: tail.max(0.0),
        end: after,
        truncated: truncated.max(0.0),
        follows_content: false,
    })
}

/// Whether the `height` of `id` computes to `auto`: it is `auto`, or a
/// percentage of a parent whose height is not definite (CSS 2, 10.5).
fn computes_to_auto_height(tree: &LayoutSession<'_>, id: usize) -> bool {
    let height = style_of(tree, id).size().height;
    height.is_auto()
        || resolve_dimension(height, None).is_none()
            && tree
                .parent_of(id)
                .is_none_or(|parent| !has_definite_height(tree, parent))
}

/// Whether the `height` of `id` is a length, or a percentage of a parent
/// whose height is definite in turn.
fn has_definite_height(tree: &LayoutSession<'_>, id: usize) -> bool {
    let height = style_of(tree, id).size().height;
    style_dimension_length(height).is_some() || !computes_to_auto_height(tree, id)
}

/// The height of a wrapper that has one of its own, as the columns take it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OwnHeight {
    /// The entry of the flow that starts the wrapper.
    open: usize,
    /// The height of its border box from where it starts in the columns.
    height: f32,
    /// The room that height leaves between the bottom of the margin box of
    /// its last in-flow box and the padding below it, when no column end
    /// falls between them.
    tail: f32,
    /// The padding and border below its last box.
    end: f32,
    /// How much of the bottom margin of its last box reaches past the
    /// height, which the wrapper truncates.
    truncated: f32,
    /// Whether the wrapper is as tall as its boxes, as one whose `min-height`
    /// or `max-height` does not bind is: its end is that of a wrapper with no
    /// height of its own, and the margin below its last box collapses
    /// through it.
    follows_content: bool,
}

/// The number of paragraphs inside `id` when it is a wrapper whose boxes all
/// join the flow of the columns, as [`Flow`] takes them.
pub(super) fn wrapped_paragraphs(tree: &LayoutSession<'_>, id: usize) -> Option<usize> {
    let mut pending = vec![(id, 0usize)];
    let mut paragraphs = 0;
    // The room besides the paragraphs: sized boxes with no lines, and the
    // padding or border above or below the boxes of a wrapper, which the columns place
    // as they place a box.
    let mut room = 0;
    // Whether a wrapper has a height of its own.
    let mut sized = false;
    while let Some((wrapper, depth)) = pending.pop() {
        if depth >= MAX_WRAPPER_DEPTH || !is_flow_wrapper(tree, wrapper) {
            return None;
        }
        sized |=
            may_leave_room_below_boxes(tree, wrapper) && !height_follows_content(tree, wrapper);
        // The room a height of its own leaves below its boxes is cut at a
        // column end as such padding is. A zero height leaves none.
        if has_block_edges(tree, wrapper) || may_leave_room_below_boxes(tree, wrapper) {
            room += 1;
        }
        for child in flow_children(tree, wrapper) {
            let node = &tree.nodes[child];
            if !node.is_in_document() || node.is_display_none() {
                continue;
            }
            if is_flow_wrapper(tree, child) {
                pending.push((child, depth + 1));
            } else if !is_wrapped_box(tree, child) {
                return None;
            } else if is_wrapped_leaf(tree, child) {
                room += 1;
            } else if node.kind() != NodeKind::Text {
                paragraphs += 1;
            }
        }
    }
    // Room with no paragraph beside it is left to the strategies for boxes
    // with no lines, unless a wrapper has a height of its own: only the flow
    // of the columns slices it and carries the boxes that overflow it on
    // into later columns.
    Some(if paragraphs > 0 || sized {
        paragraphs + room
    } else {
        0
    })
}

/// Whether the `height`, `min-height` or `max-height` of `id` is a length or
/// percentage other than zero. Such a wrapper may leave room below its
/// boxes, and one as tall as its boxes still ends as the flow places it.
fn may_leave_room_below_boxes(tree: &LayoutSession<'_>, id: usize) -> bool {
    let style = style_of(tree, id);
    let heights: [Dimension; 3] = [
        style.size().height,
        style.min_size().height.into(),
        style.max_size().height.into(),
    ];
    heights
        .iter()
        .any(|&value| resolve_dimension(value, Some(1.0)).is_some_and(|v| v > 0.0))
}

/// Whether the wrapper `id` has padding or border above its boxes or below
/// them.
fn has_block_edges(tree: &LayoutSession<'_>, id: usize) -> bool {
    lineless::has_block_edge_decorations(&style_of(tree, id))
}

/// Whether `id`, inside a wrapper, is a sized box with no lines that joins
/// the flow beside the paragraphs, as one does among the container's own
/// boxes.
fn is_wrapped_leaf(tree: &LayoutSession<'_>, id: usize) -> bool {
    lineless::is_sized_leaf(tree, id) && insets_are_a_relative_offset(tree, id)
}

/// Whether `id`, inside a wrapper, can join the flow of the columns: white
/// space, a paragraph of lines alone, with no padding or border above or
/// below them, that spans no columns, a sized box of lines, or a sized box
/// with no lines (see [`is_wrapped_leaf`]). The page stream also takes an
/// empty box with no height (see [`takes_no_room`]).
fn is_wrapped_box(tree: &LayoutSession<'_>, id: usize) -> bool {
    wrapped_box(tree, id, false)
}

/// [`is_wrapped_box`] that, with `edges`, also takes a paragraph with
/// padding or border above or below its lines.
fn wrapped_box(tree: &LayoutSession<'_>, id: usize, edges: bool) -> bool {
    let node = layout_node(tree, id);
    if node.kind() == NodeKind::Text {
        return node.ifc.is_none();
    }
    if is_wrapped_leaf(tree, id) || edges && takes_no_room(tree, id) {
        return true;
    }
    node.ifc.is_some()
        && node.ifc_boxes().is_empty()
        && !style_of(tree, id).float().is_floated()
        && !spans_the_columns(tree, id)
        && (edges || !lineless::has_block_edge_decorations(&style_of(tree, id)))
        && (!is_sized_paragraph(tree, id) || insets_are_a_relative_offset(tree, id))
}

/// Whether `node`, laid out with no height, is a `flow-root`, flex or grid
/// container: a box that starts a formatting context of its own, which keeps
/// the margins above and below it apart (CSS 2, 8.3.1).
fn starts_own_context_without_room(node: &crate::node::Node) -> bool {
    node.layout.size.height == 0.0
        && matches!(
            node.display(),
            DisplayValue::FlowRoot | DisplayValue::Flex | DisplayValue::Grid
        )
}

/// Whether `id` is a plain block with nothing in it and no block size: an
/// empty box whose margins collapse through it, or an empty container that
/// starts a formatting context of its own and keeps them apart (see
/// [`starts_own_context_without_room`]), which stands in the flow as a box
/// with no height.
fn takes_no_room(tree: &LayoutSession<'_>, id: usize) -> bool {
    let node = layout_node(tree, id);
    node.layout.size.height == 0.0
        && node.ifc.is_none()
        && (lineless::is_margin_only_block(tree, id)
            || is_wrapped_leaf(tree, id)
            || starts_own_context_without_room(node)
                && lineless::is_plain_box_apart_from_display(tree, id, false)
                && lineless::rendered_elements(tree, id).next().is_none()
                && flow_children(tree, id).is_empty())
}

/// Whether `id` is a `column-span: all` box that spans the columns of the
/// multicol container it sits in. One inside a `flow-root` box between them
/// spans nothing: a spanner must be in the same block formatting context as
/// its container (CSS Multi-column Layout 1, 6.1), so it is an ordinary block
/// in the flow of the columns.
fn spans_the_columns(tree: &LayoutSession<'_>, id: usize) -> bool {
    if !tree.nodes[id].column_span_all {
        return false;
    }
    let mut current = tree.parent_of(id);
    while let Some(ancestor) =
        current.filter(|&ancestor| !tree.nodes[ancestor].is_multicol_container())
    {
        if starts_formatting_context(&tree.nodes[ancestor]) {
            return false;
        }
        current = tree.parent_of(ancestor);
    }
    true
}

/// Whether `node`, a block, starts a block formatting context of its own,
/// as a `flow-root` box does. Margins do not collapse through its edges
/// (CSS 2, 8.3.1), and a `column-span: all` box inside it spans nothing.
fn starts_formatting_context(node: &crate::node::Node) -> bool {
    node.display() == DisplayValue::FlowRoot || node.roots_block_context()
}

/// Whether `id` is a wrapper whose boxes join the flow of the columns: a
/// block that holds only blocks. Its width, which its boxes are laid out in,
/// is resolved against the column, whatever sizes it states, so each piece
/// of it in a column is as wide as the box. Its margins adjoin those of its
/// first and last boxes, unless it starts a formatting context of its own, as
/// a `flow-root` box does (see
/// [`starts_formatting_context`]), or padding or border above or below them
/// keeps them apart: that edge is room in the flow, which a column end cuts,
/// unless `box-decoration-break: clone` repeats it in every column, which the
/// flow does not model. Padding and border at its sides narrow its boxes,
/// which are laid out in it. Its background and borders are cut where its
/// boxes break, a piece in each column it reaches, as one effect painted over
/// the whole box could not be. It may avoid a break before or after itself
/// (`avoid` or `avoid-column`), which the flow keeps a column end clear of.
pub(super) fn is_flow_wrapper(tree: &LayoutSession<'_>, id: usize) -> bool {
    flow_wrapper(tree, id, false)
}

/// [`is_flow_wrapper`] that, with `breaks`, lets the wrapper force a column
/// break before or after itself. Either way, the wrapper may avoid one, which
/// a caller keeps a column end clear of, or keeps the wrapper out of its
/// strategy for.
fn flow_wrapper(tree: &LayoutSession<'_>, id: usize, breaks: bool) -> bool {
    let node = layout_node(tree, id);
    if node.kind() != NodeKind::Element
        || node.ifc.is_some()
        || node.formatting_context != FormattingContext::Block
        || !matches!(
            node.layout_position(),
            Position::Static | Position::Relative
        )
        || node.paints_whole_box_effects
        || spans_the_columns(tree, id)
        || node.break_inside != raikiri_style::property::BreakInside::Auto
        || (node.clones_box_decorations && has_block_edges(tree, id))
        || !matches!(
            node.display(),
            DisplayValue::Block | DisplayValue::ListItem | DisplayValue::FlowRoot
        )
        // The flow keeps a column end clear of a break the wrapper avoids
        // before or after itself (see `Paragraph::avoids_before`).
        || !lineless::is_plain_box_apart_from_display_and_avoids(tree, id, breaks)
    {
        return false;
    }
    let style = style_of(tree, id);
    let margin = style.margin();
    !margin.top.is_auto()
        && !margin.bottom.is_auto()
        // An aspect ratio gives the wrapper a height of its own, which its
        // boxes alone would not take up.
        && style.aspect_ratio().is_none()
        && (!breaks && takes_height_of_its_own(tree, id) || height_follows_content(tree, id))
        && lineless::rendered_elements(tree, id).next().is_some()
}

/// Whether the height of `id` comes from its boxes alone: its `height`,
/// `min-height` and `max-height` are all `auto`.
pub(super) fn height_follows_content(tree: &LayoutSession<'_>, id: usize) -> bool {
    let style = style_of(tree, id);
    style.size().height.is_auto()
        && style.min_size().height.is_auto()
        && style.max_size().height.is_auto()
}

/// Whether `id` has a `height`, `min-height` or `max-height` that is a length
/// or a percentage, and none that is an intrinsic keyword, which the columns
/// would have to resolve against the fragments of its content. Layout gives
/// such a wrapper its used height before the columns place it: its boxes
/// break between the columns as those of any wrapper do, and the room the
/// height leaves below its last box is cut where a column ends, as padding
/// there is (Chromium).
fn takes_height_of_its_own(tree: &LayoutSession<'_>, id: usize) -> bool {
    let style = style_of(tree, id);
    let stated = |value: Dimension| resolve_dimension(value, Some(0.0)).is_some();
    let heights: [Dimension; 3] = [
        style.size().height,
        style.min_size().height.into(),
        style.max_size().height.into(),
    ];
    heights.iter().any(|&value| !value.is_auto())
        && heights
            .iter()
            .all(|&value| value.is_auto() || stated(value))
}

/// Whether the wrapper `id` paints a background or borders, which a piece of
/// it in each column it reaches shows, or clips what it holds, which a piece
/// of it in each column clips there (see [`lineless::is_cut_clipping_box`]).
pub(super) fn paints_pieces(tree: &LayoutSession<'_>, id: usize) -> bool {
    layout_node(tree, id).paints_background_color
        || style_of(tree, id).border() != Edges::splat(LengthPercentage::ZERO)
        || lineless::is_cut_clipping_box(tree, id)
}

/// The least room a column needs to take a piece of a sliced box, and the
/// least of the box a piece leaves for the next column: one layout unit
/// (1/64px), the precision browsers lay boxes out at.
pub(super) const SLICE_MIN_ROOM: f32 = 1.0 / 64.0;

/// The most pieces the planner cuts a box with no lines into. A box that
/// needs more is left to the other strategies, so a tall box in short
/// columns cannot allocate or loop without end.
pub(super) const MAX_SLICED_PIECES: usize = 1024;

struct Paragraph {
    extents: Vec<(f32, f32)>,
    margin_top: f32,
    margin_bottom: f32,
    orphans: usize,
    widows: usize,
    /// Block size of the padding and border above the first line.
    edge_start: f32,
    /// Block size of the padding and border below the last line.
    edge_end: f32,
    /// The edges repeat in every piece (`box-decoration-break: clone`):
    /// each piece holds the edge above its first line and the edge below its
    /// last, not only the pieces that hold the first and last lines.
    cloned: bool,
    /// For a box the columns hold whole or slice, the number of lines it
    /// holds: the one fragment of a whole box, or the first piece of a sliced
    /// one whose lines no column end breaks, reaches all of them, however many
    /// extents the plan gives it.
    held_lines: Option<usize>,
    /// For a box the columns hold whole or slice, the block offset its held
    /// lines reach from the top of its border box: a sliced box whose lines no
    /// column end breaks keeps them all in its first piece.
    held_reach: f32,
    /// For a sliced box of lines with no padding or border above or below
    /// them, the block extents of its lines. A column end that cuts them
    /// breaks between two lines: the lines after the break go to the top of
    /// the next column, in the next piece, where they may overflow its end
    /// and overlap what follows the box (Chromium). Empty for every other
    /// paragraph, whose lines all lie in its first piece.
    held_extents: Vec<(f32, f32)>,
    /// A monolithic box that stays whole at the top of an empty column even
    /// when it is taller than the column, overflowing its end.
    overflows: bool,
    /// A sized box whose one extent the columns cut wherever a column ends: a
    /// piece of it fills the rest of each column it reaches. The lines of one
    /// that holds lines lie in its first piece, unless `held_extents` lets a
    /// column end break between them.
    sliced: bool,
    /// The padding above the first box of a wrapper, with the index of the
    /// entry that closes the wrapper. A break between it and that box is a
    /// last resort: the columns break before the wrapper when what comes
    /// before it gives them a place to, and balance taller rather than take
    /// that break.
    opens: Option<usize>,
    /// The padding below the last box of a wrapper. Balanced columns grow
    /// rather than break between it and that box.
    closes: bool,
    /// A sized box with no lines. A column end may cut it even where these
    /// columns hold it whole, so the padding above it needs none of it at the
    /// top of a column.
    sized_leaf: bool,
    /// The block-start and block-end border and padding of a `sliced` box
    /// whose pieces slice them. A box goes on to the next column when only
    /// some of the first fit; a column end that would fall inside the second
    /// falls where its content ends, and they go on alone at the top of the
    /// next column (Chromium).
    slice_edges: (f32, f32),
    /// A forced column break comes before the box, from its own
    /// `break-before` or the `break-after` of the box before it.
    break_before: bool,
    /// A break between columns before the box is avoided, by its own
    /// `break-before` or the `break-after` of the box before it (`avoid` or
    /// `avoid-column`): a column end that would fall there falls at the last
    /// break before it in its column that nothing avoids (CSS Fragmentation
    /// 3, 4.4).
    avoids_before: bool,
    /// A paragraph that avoids breaks between columns inside it
    /// (`break-inside: avoid` or `avoid-column`): it goes on whole to the
    /// next column when the rest of its column is too short for it, and
    /// breaks between its lines only in a column that holds nothing before
    /// it, as no other break is left there (Chromium). `avoid-page` asks
    /// nothing of the breaks between columns, even those that end a page
    /// (Chromium).
    avoids_break: bool,
    /// For the end of a wrapper with a height of its own, that height: the
    /// wrapper ends where its border box has taken it in the columns, a gap
    /// that a column end leaves above a line inside it included, as a box
    /// with no lines does (Chromium).
    own_height: Option<OwnHeight>,
}

impl Paragraph {
    /// Whether this is the start or the end of a wrapper with no padding,
    /// which takes no room in the flow and only keeps the margins on either
    /// side of it apart.
    fn is_edge(&self) -> bool {
        matches!(self.extents.as_slice(), [(top, bottom)] if bottom <= top)
    }

    /// A box the columns hold whole: its block size is the one extent of a
    /// paragraph of one line, so no break falls inside it, unless `sliced` is
    /// then set. `lines` is the number of lines it holds, if any.
    fn whole_box(height: f32, margin_top: f32, margin_bottom: f32, lines: Option<usize>) -> Self {
        Self {
            break_before: false,
            avoids_before: false,
            opens: None,
            closes: false,
            sized_leaf: false,
            extents: vec![(0.0, height)],
            margin_top,
            margin_bottom,
            orphans: 1,
            widows: 1,
            edge_start: 0.0,
            edge_end: 0.0,
            cloned: false,
            held_lines: lines,
            held_reach: 0.0,
            held_extents: Vec::new(),
            overflows: false,
            sliced: false,
            slice_edges: (0.0, 0.0),
            avoids_break: false,
            own_height: None,
        }
    }

    /// The first of the last `widows` lines: a break before it leaves the
    /// widows, and a break after it leaves fewer.
    fn widows_cut(&self) -> usize {
        self.extents.len().saturating_sub(self.widows)
    }
}

pub(super) fn balance(
    tree: &LayoutSession<'_>,
    entries: &[Measurement],
    context: FragmentationContext,
) -> Option<Group> {
    let flow = Flow::of(tree, entries, true).unwrap_or_else(|| Flow::plain(entries));
    let Collected {
        paragraphs,
        paragraph_count,
        has_empty,
        high,
        room,
        sized_leaf,
        has_floats,
    } = collect(
        tree,
        &flow,
        true,
        BlockEdges::Sliced,
        SizedBoxes::All,
        None,
        true,
    )?;
    // A chain of wrappers around one paragraph keeps the strategies of such
    // chains, unless the wrappers hold room that those cannot place, a sized
    // box with no lines stands beside the paragraph, which the columns slice,
    // or the paragraph is a sliced box whose lines a column end may break
    // between, or has padding or border above or below its lines, which only
    // this plan slices.
    let cut_lines = paragraphs
        .iter()
        .flatten()
        .any(|paragraph| paragraph.sliced && !paragraph.held_extents.is_empty());
    let decorated = paragraphs
        .iter()
        .flatten()
        .any(|paragraph| paragraph.edge_start + paragraph.edge_end > 0.0);
    // A wrapper with a height of its own, which only this plan slices or lets
    // its boxes overflow into later columns, needs it even with no paragraph.
    if paragraph_count == 0 && !has_sized_wrapper(&paragraphs)
        || (paragraph_count == 1
            && !has_empty
            && !room
            && !sized_leaf
            && !cut_lines
            && !decorated
            && !has_floats
            && (!flow.has_wrappers() || chain_takes(tree, &flow)))
        || !high.is_finite()
        || context.column_count == 0
    {
        return None;
    }
    let ceiling = high + repeated_edges(&paragraphs, context);
    let (group, height) = balanced(&paragraphs, context, ceiling)?;
    let mut group = finish_group(group.placements, height);
    // Balanced columns are at least as tall as the floats reach, as
    // Chromium balances them, so no column end cuts a float.
    let reach = if has_floats {
        floats_reach(tree, &flow.entries, &group)?
    } else {
        0.0
    };
    if reach > group.height + LINE_EPSILON {
        group = finish_group(fill(&paragraphs, context, reach, false)?.placements, reach);
    }
    // A plan whose column end cuts the lines of a sliced box is left to the
    // other strategies.
    boxes_with_cut_lines(&paragraphs, &group)
        .is_empty()
        .then_some(())?;
    (!has_floats || floats_fit(tree, &flow.entries, &group)).then_some(())?;
    group.flow = flow.has_wrappers().then_some(flow);
    Some(group)
}

/// How far down its column the lowest float that rides the lines of a
/// paragraph of `entries`, the flow that `group` was planned from, reaches,
/// as `group` places those lines, or `None` when a float does not start in
/// the column of its line or the lines beside it go on to the next column.
fn floats_reach(tree: &LayoutSession<'_>, entries: &[Measurement], group: &Group) -> Option<f32> {
    let mut reach = 0.0f32;
    // Only the entries that are placed paragraphs carry floats on lines.
    let paragraphs = entries
        .iter()
        .zip(&group.placements)
        .filter_map(|(entry, placement)| {
            let node = layout_node(tree, entry.0);
            let lines = node.ifc.as_ref().and_then(|root| root.lines.as_ref());
            Some((entry, node, placement.as_ref().zip(lines)?))
        });
    for (entry, node, (placement, lines)) in paragraphs {
        let floats = line_floats(tree, entry.0).unwrap_or_default();
        let layout = entry.2;
        for float in &floats {
            let (index, range) = placement
                .fragments
                .iter()
                .enumerate()
                .find(|(_, range)| (range.line_start..range.line_end).contains(&float.line))?;
            // The first piece starts where the box does, a later one at the
            // top of its column, below the padding and border when the piece
            // has them: the first always, the others only when the box clones
            // its decorations.
            let edge = layout.border.top + layout.padding.top;
            let top = if index == 0 { placement.first_y } else { 0.0 }
                + if index == 0 || node.clones_box_decorations {
                    edge
                } else {
                    0.0
                };
            let start = lines.lines[range.line_start].block_offset();
            // The lines beside the float were laid out narrowed by it, so
            // none of them may go on to the next column.
            let beside = lines
                .lines
                .get(range.line_end)
                .is_some_and(|next| next.block_offset() < float.bottom - LINE_EPSILON);
            (!beside).then_some(())?;
            reach = reach.max(top + float.bottom - start);
        }
    }
    Some(reach)
}

/// Whether each float of `entries` ends in the column of the line it starts
/// on, as `group` places those lines. A float that a column end would cut is
/// a box that breaks on its own, which this plan does not slice, so the plan
/// is left to the other strategies.
fn floats_fit(tree: &LayoutSession<'_>, entries: &[Measurement], group: &Group) -> bool {
    floats_reach(tree, entries, group).is_some_and(|reach| reach <= group.height + LINE_EPSILON)
}

/// Whether the strategies for a chain of wrappers around one paragraph place
/// `flow`: its one element of the container's own starts a chain of plain
/// blocks that ends in the paragraph (see [`plain_paragraph_chain_leaf`]). A
/// wrapper that the chain refuses, such as one with padding at its sides,
/// leaves the flow to this plan, which places the paragraph's lines at the
/// wrapper's inset.
fn chain_takes(tree: &LayoutSession<'_>, flow: &Flow) -> bool {
    let mut elements = flow
        .direct
        .iter()
        .map(|&index| flow.entries[index].0)
        .filter(|&id| tree.nodes[id].kind() == NodeKind::Element);
    let first = elements.next();
    elements.next().is_none()
        && first.is_some_and(|id| plain_paragraph_chain_leaf(tree, id).is_some())
}

/// The padding and border that cloned edges repeat in the pieces after the
/// first, one piece per line at most, beyond the edges that the height of
/// all content in one column already holds once.
fn repeated_edges(paragraphs: &[Option<Paragraph>], context: FragmentationContext) -> f32 {
    paragraphs
        .iter()
        .flatten()
        .filter(|paragraph| paragraph.cloned)
        .map(|paragraph| {
            let pieces = paragraph.extents.len().min(context.column_count);
            (paragraph.edge_start + paragraph.edge_end) * pieces.saturating_sub(1) as f32
        })
        .sum()
}

/// Whether a wrapper among `paragraphs` has a height of its own, which
/// leaves room below its boxes or lets them overflow into later columns.
fn has_sized_wrapper(paragraphs: &[Option<Paragraph>]) -> bool {
    paragraphs
        .iter()
        .flatten()
        .any(|paragraph| paragraph.own_height.is_some())
}

/// The paragraphs placed in the columns of `context` at the height that
/// balances them, with that height. `ceiling` is a height that holds them in
/// one column.
fn balanced(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    ceiling: f32,
) -> Option<(Group, f32)> {
    // A forced break between the paragraphs leaves no height that divides
    // them evenly, so the search below finds the least height that holds
    // them, starting from none.
    let divided = if paragraphs
        .iter()
        .flatten()
        .any(|paragraph| paragraph.break_before)
    {
        0.0
    } else {
        divided_height(paragraphs, context, FlowCursor::default(), ceiling)?
    };
    // A monolithic box that a column could overflow sets the least height
    // the columns balance to: the columns are at least as tall as it, as
    // Chromium balances them, so no trial holds it by overflowing.
    let monolithic = paragraphs
        .iter()
        .flatten()
        .filter(|paragraph| paragraph.overflows)
        .map(|paragraph| paragraph.extents[0].1)
        .fold(0.0, f32::max);
    let monolithic = monolithic.max(avoided_height(paragraphs, FlowCursor::default(), None));
    // A break between the lines of a paragraph leaves at least its `orphans`
    // before it and its `widows` after it, so the columns are at least as
    // tall as those lines, as Chromium balances them. The widows give way to
    // the orphans when the paragraph cannot hold both.
    let breaks = paragraphs
        .iter()
        .flatten()
        .filter_map(|paragraph| {
            // The lines of a sliced box that a column end may break between.
            let lines = if paragraph.held_extents.is_empty() {
                &paragraph.extents
            } else {
                &paragraph.held_extents
            };
            (lines.len() > 1).then_some((paragraph, lines))
        })
        .map(|(paragraph, lines)| {
            let count = lines.len();
            let orphans = paragraph.orphans.clamp(1, count);
            let widows = paragraph.widows.min(count - orphans).max(1);
            (lines[orphans - 1].1 - lines[0].0).max(lines[count - 1].1 - lines[count - widows].0)
        })
        .fold(0.0, f32::max);
    // When the lines a break needs already fit, the columns are that tall;
    // otherwise the search starts from the monolithic boxes.
    let floor = monolithic.max(breaks).min(ceiling);
    let fits_floor = breaks > monolithic && fill_strictly(paragraphs, context, floor).is_some();
    // Trial work and storage depend on shaped lines, never the declared count.
    let (mut low, mut high) = if fits_floor {
        (floor, floor)
    } else {
        (monolithic.min(ceiling), ceiling)
    };
    for _ in 0..32 {
        if high - low <= 0.001 {
            break;
        }
        let trial = (low + high) * 0.5;
        // A trial must hold every piece of a sliced box: dropping a remainder
        // below a layout unit as rounding would let a height just short of
        // the one that holds it in fewer columns pass.
        if fill_strictly(paragraphs, context, trial).is_some() {
            high = trial;
        } else {
            low = trial;
        }
    }
    // The columns are as tall as the content in one column divided among them,
    // or, when the breaks between the boxes leave no room for that, as the
    // least height that holds them. The margin below the last box does not
    // have to fit in the columns, but counts in what is divided.
    let group = fill(paragraphs, context, divided.max(high), false)?;
    // A last line that goes to the next column with the padding below it can
    // leave every column shorter than the least height that holds the
    // content: the columns keep that height, as Chromium balances them, at
    // the layout unit just above the tallest height that failed.
    let least = if group.height + 0.01 < low {
        ((low * 64.0).floor() / 64.0 + 1.0 / 64.0).min(high)
    } else {
        group.height
    };
    let height = divided.max(least);
    Some((group, height))
}

/// The height of the tallest of the paragraphs from `resume` up to `until`
/// that avoid breaks inside them: balanced columns are at least that tall,
/// where they may be, so that no column end cuts such a paragraph
/// (Chromium). A paragraph that an earlier break cut sets none. The first
/// paragraph of the flow, and one after a forced break, take the margins
/// above them too, which no break before them cuts.
fn avoided_height(
    paragraphs: &[Option<Paragraph>],
    resume: FlowCursor,
    until: Option<FlowCursor>,
) -> f32 {
    let from = resume.paragraph + usize::from(resume.line > 0 || resume.offset > 0.0);
    let to = until.map_or(paragraphs.len(), |next| next.paragraph);
    let mut leading = (resume == FlowCursor::default()).then(Margins::default);
    let mut tallest = 0.0f32;
    for paragraph in paragraphs.iter().take(to).skip(from).flatten() {
        let lines = paragraph.extents.first().zip(paragraph.extents.last());
        // A forced break starts a column at the paragraph, which keeps the
        // margins above it there, as at the start of the flow.
        if paragraph.break_before {
            leading = Some(Margins::default());
        }
        let above = match leading {
            Some(margins) => {
                let margins = margins.with(paragraph.margin_top);
                leading = if lines.is_some() {
                    None
                } else {
                    Some(margins.with(paragraph.margin_bottom))
                };
                margins.value().max(0.0)
            }
            None => 0.0,
        };
        if let Some((first, last)) = lines.filter(|_| paragraph.avoids_break) {
            tallest =
                tallest.max(above + last.1 - first.0 + paragraph.edge_start + paragraph.edge_end);
        }
    }
    tallest
}

/// The height of the tallest run of lines that a break between the lines of
/// a paragraph from `resume` on keeps together: its `orphans` before the
/// break and its `widows` after it, with the padding and border that sit
/// with them in their columns. The last page's balanced columns are at least
/// that tall, as Chromium balances them; the widows give way to the orphans
/// when the lines left cannot hold both. The sized boxes that the page stream
/// takes hold no lines, so every paragraph here with lines breaks between
/// its own lines.
fn break_height(paragraphs: &[Option<Paragraph>], resume: FlowCursor) -> f32 {
    let mut tallest = 0.0f32;
    for (index, paragraph) in paragraphs.iter().enumerate().skip(resume.paragraph) {
        let Some(paragraph) = paragraph else {
            continue;
        };
        let start = if index == resume.paragraph {
            resume.line
        } else {
            0
        };
        let lines = &paragraph.extents[start.min(paragraph.extents.len())..];
        let count = lines.len();
        if count < 2 {
            continue;
        }
        let lead = if start == 0 || paragraph.cloned {
            paragraph.edge_start
        } else {
            0.0
        };
        let orphans = paragraph.orphans.clamp(1, count);
        let widows = paragraph.widows.min(count - orphans);
        let (lead_after, tail_before) = if paragraph.cloned {
            (paragraph.edge_start, paragraph.edge_end)
        } else {
            (0.0, 0.0)
        };
        let first = lead + lines[orphans - 1].1 - lines[0].0 + tail_before;
        // Lines too few for the orphans and the widows after them keep the
        // orphans only, without the edge below the last line: what of that
        // edge does not fit moves a line on to the next column.
        let last = if widows == 0 {
            0.0
        } else {
            lead_after + lines[count - 1].1 - lines[count - widows].0 + paragraph.edge_end
        };
        tallest = tallest.max(first).max(last);
    }
    tallest
}

/// The height of the paragraphs from `resume` in one column, with the margins
/// between them and the one below the last, divided among the columns of
/// `context`. `ceiling` is a height that holds them in one column.
fn divided_height(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    resume: FlowCursor,
    ceiling: f32,
) -> Option<f32> {
    let one_column = FragmentationContext {
        column_count: 1,
        ..context
    };
    // A forced break between what remains ends the one column, so there is
    // no such height: the least height that holds what remains stands.
    let stacked = fill_chunk(paragraphs, one_column, ceiling, resume, true)?;
    stacked
        .next
        .is_none()
        .then_some(stacked.group.height / context.column_count as f32)
}

/// Place paragraphs in columns of the definite height `height` in source
/// order, starting a column at each forced column break between them and
/// continuing in overflow columns past the last one (CSS Multi-column 1,
/// 8.2).
pub(super) fn fill_definite(
    tree: &LayoutSession<'_>,
    entries: &[Measurement],
    context: FragmentationContext,
    height: f32,
) -> Option<Group> {
    let flow = Flow::of(tree, entries, true).unwrap_or_else(|| Flow::plain(entries));
    let Collected {
        mut paragraphs,
        paragraph_count,
        high: ceiling,
        room,
        has_floats,
        ..
    } = collect(
        tree,
        &flow,
        true,
        BlockEdges::Sliced,
        SizedBoxes::All,
        Some(height),
        true,
    )?;
    let flow = flow.has_wrappers().then_some(flow);
    // A chain of wrappers around one paragraph keeps the strategies of such
    // chains, unless the wrappers hold room that those cannot place. A
    // wrapper with a height of its own needs this plan even with no
    // paragraph, as in balanced columns.
    if paragraph_count == 0 && !has_sized_wrapper(&paragraphs)
        || flow
            .as_ref()
            .is_some_and(|flow| paragraph_count == 1 && !room && chain_takes(tree, flow))
        || !height.is_finite()
        || height <= 0.0
    {
        return None;
    }
    // A sliced box whose lines a column end would cut goes whole to a column
    // instead. Each round makes at least one more box whole, and a whole box
    // is never cut, so the rounds end.
    loop {
        let group = fill_definite_paragraphs(&paragraphs, context, height, ceiling)?;
        let cut = boxes_with_cut_lines(&paragraphs, &group);
        if cut.is_empty() {
            let group = Group { flow, ..group };
            let placed = group
                .flow
                .as_ref()
                .map_or(entries, |flow| &flow.entries[..]);
            return (!has_floats || floats_fit(tree, placed, &group)).then_some(group);
        }
        for index in cut {
            if let Some(paragraph) = paragraphs[index].as_mut() {
                paragraph.sliced = false;
                paragraph.held_extents.clear();
            }
        }
    }
}

/// [`fill_definite`] for collected `paragraphs`, which `ceiling` holds in one
/// column.
fn fill_definite_paragraphs(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
    ceiling: f32,
) -> Option<Group> {
    // Columns that balance are as tall as their content needs, up to the
    // height of the container (CSS Multi-column 1, 8.1). Content that needs
    // more fills the container's height, and continues in overflow columns
    // below, so only content that fits is balanced.
    if context.column_fill != ColumnFillValue::Auto
        && context.column_count > 0
        && fill(paragraphs, context, height, false).is_some()
        && let Some((group, balanced)) = balanced(
            paragraphs,
            context,
            ceiling + repeated_edges(paragraphs, context),
        )
        && let Some(balanced) = balanced_below(balanced, height)
    {
        return Some(finish_group(group.placements, balanced));
    }
    let unbounded = FragmentationContext {
        column_count: usize::MAX,
        ..context
    };
    // A piece broken at a column's end runs to that end, as the columns
    // share the container's height.
    let group = fill(paragraphs, unbounded, height, false)?;
    Some(finish_group(group.placements, height))
}

/// The indices of the sliced boxes of lines in `group` whose lines a column
/// end cuts inside its first piece without a break between them: the lines
/// a piece holds must lie inside it, unless the break sent the rest on to the
/// next piece.
fn boxes_with_cut_lines(paragraphs: &[Option<Paragraph>], group: &Group) -> Vec<usize> {
    paragraphs
        .iter()
        .zip(&group.placements)
        .enumerate()
        .filter_map(|(index, (paragraph, placement))| {
            let (paragraph, placement) = (paragraph.as_ref()?, placement.as_ref()?);
            (paragraph.sliced
                && paragraph
                    .held_lines
                    .is_some_and(|held| placement.fragments[0].line_end >= held)
                && placement.fragments.len() > 1
                && paragraph.held_reach > placement.first_height + f32::EPSILON)
                .then_some(index)
        })
        .collect()
}

/// The end of the lines that the piece of the sliced box `paragraph` from
/// line `start` on holds, when `room` of a column is left for it: all the
/// lines left, or, when the column ends before the last of them, the lines
/// above the break that the column end cuts. The piece keeps `paragraph`'s
/// orphans, and its widows where the orphans leave lines for them. `Some(None)`
/// when the column holds too few lines for the orphans and has `content`
/// before the box, which then goes on to the next column. An empty column
/// that holds too few lines for them holds the lines that fit, unless the
/// fill is `strict`, as a trial of balanced columns is, which taller columns
/// pass instead. `None` when no line fits an empty column.
fn piece_lines(
    paragraph: &Paragraph,
    start: usize,
    (room, height): (f32, f32),
    content: bool,
    strict: bool,
) -> Option<Option<usize>> {
    let held = paragraph.held_lines.unwrap_or(1);
    let lines = &paragraph.held_extents;
    if start >= lines.len() {
        return Some(Some(held));
    }
    // The first piece begins at the top of the box, and a later one with its
    // first line.
    let origin = if start == 0 { 0.0 } else { lines[start].0 };
    let fitting =
        start + lines[start..].partition_point(|line| line.1 - origin <= room + f32::EPSILON);
    if fitting >= held {
        return Some(Some(held));
    }
    // Widows taller than a column are dropped, as for a paragraph.
    let widows = paragraph.widows.clamp(1, held);
    let widows = if lines[held - 1].1 - lines[held - widows].0 <= height + f32::EPSILON {
        widows
    } else {
        1
    };
    // The break keeps the orphans before it and moves up for the widows of
    // the last piece where it can, as a paragraph's does.
    let orphans = paragraph.orphans.clamp(1, held - start);
    if fitting >= start + orphans {
        return Some(Some(super::constrained_chain::piece_end(
            start,
            fitting,
            held,
            (orphans, widows),
        )));
    }
    if content {
        return Some(None);
    }
    (fitting > start && !strict).then_some(Some(fitting))
}

/// Which sized boxes [`collect`] takes between the paragraphs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SizedBoxes {
    /// None of them.
    None,
    /// Sized boxes with nothing inside them.
    Leaves,
    /// Those, and sized boxes with lines inside their height.
    All,
}

/// The paragraphs of `entries` with their line extents, when each entry is a
/// plain paragraph. With `atomics`, a paragraph may hold atomic inlines, which
/// go to the column of their line. The row and page streams place only lines,
/// so they pass `false` and leave such a paragraph to the other strategies.
/// With `edges` sliced, a paragraph may have padding and border above its
/// first line and below its last, which its pieces slice; only a stream that
/// places those edges with the lines passes that. With `sized`, a sized box
/// with nothing inside it, or with lines inside its height, may stand between
/// the paragraphs, which a column end slices; only the streams that place the
/// pieces of such a box pass that; the page stream takes only the boxes with
/// nothing inside them ([`SizedBoxes::Leaves`]). With `boxes`, the height of the columns of
/// a stream that fills definite-height columns, a box that makes a formatting
/// context of its own and holds one row of lines no taller than a column may
/// stand there too, which goes whole to one.
/// The entries of `flow` inside its wrappers may also be sized boxes with no
/// lines, and the start and end of a wrapper may have padding: both are room
/// besides the paragraphs, which [`Collected::room`] notes.
/// With `forced`, the flow may have forced column breaks between its boxes,
/// which [`Paragraph::break_before`] notes; the fill of the streams that pass
/// that starts a column at each.
fn collect(
    tree: &LayoutSession<'_>,
    flow: &Flow,
    atomics: bool,
    edges: BlockEdges,
    sized: SizedBoxes,
    boxes: Option<f32>,
    forced: bool,
) -> Option<Collected> {
    let entries = &flow.entries;
    let mut paragraphs = Vec::with_capacity(entries.len());
    let mut paragraph_count = 0;
    let mut has_empty = false;
    let mut high = 0.0;
    let mut room = false;
    let mut sized_leaf = false;
    let mut has_floats = false;
    for (index, &(child, ref output, layout, margin_top, margin_bottom, _)) in
        entries.iter().enumerate()
    {
        let role = flow.roles[index];
        if role != Role::Box {
            // The start and the end of a wrapper take no room but its padding
            // and border above its first box, or below its last, which a column end
            // slices as it does a box with no lines. The margins count,
            // collapsing through them with the ones around them where no such
            // padding keeps them apart. The edges of a `flow-root` box keep
            // them apart too, as it starts a formatting context of its own
            // (CSS 2, 8.3.1): such an edge stands in the flow as a piece with
            // no height.
            // The room that the height of a wrapper leaves below its last
            // box is part of its end, which keeps the margins of that box
            // apart from its own.
            // A wrapper as tall as its boxes ends as one with no height of
            // its own does, but still needs this plan: the strategies for a
            // chain of wrappers around one paragraph take no height.
            room |= has_block_edges(tree, child) || flow.tails[index].is_some();
            let own = flow.tails[index].filter(|own| !own.follows_content);
            let tail = own.map(|own| own.tail);
            let (before, after) = block_edges(&layout);
            // A negative margin above the end cancels the part of the margin
            // below the last box that the height truncates.
            let margin_top = match own {
                Some(own) if role == Role::Close => margin_top - own.truncated,
                _ => margin_top,
            };
            let edge = if matches!(role, Role::Open(_)) {
                before
            } else {
                after + tail.unwrap_or(0.0)
            };
            (margin_top.is_finite() && margin_bottom.is_finite() && edge.is_finite())
                .then_some(())?;
            high += edge + margin_top.abs() + margin_bottom.abs();
            let separates =
                edge > 0.0 || tail.is_some() || starts_formatting_context(layout_node(tree, child));
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                opens: match role {
                    Role::Open(close) if separates => Some(close),
                    _ => None,
                },
                // The end of a wrapper with a height of its own is cut where
                // a column ends, padding and all, and keeps no line with it
                // (Chromium).
                closes: role == Role::Close && edge > 0.0 && tail.is_none(),
                sized_leaf: false,
                slice_edges: (0.0, 0.0),
                extents: if separates {
                    vec![(0.0, edge)]
                } else {
                    Vec::new()
                },
                margin_top,
                margin_bottom,
                orphans: 1,
                widows: 1,
                edge_start: 0.0,
                edge_end: 0.0,
                cloned: false,
                held_lines: None,
                held_reach: 0.0,
                held_extents: Vec::new(),
                overflows: false,
                sliced: separates,
                avoids_break: false,
                own_height: own,
            }));
            continue;
        }
        // A sized box with no lines inside a wrapper is sliced where a column
        // ends, as one outside it is, unless it avoids breaks or a cut would
        // paint it wrong: then it goes whole to a column that holds it. Such
        // a box taller than the columns of a definite height is left to the
        // other strategies.
        if flow.parents[index].is_some()
            && is_wrapped_leaf(tree, child)
            && !takes_no_room(tree, child)
        {
            let sliced = lineless::slices_sized_leaf(tree, child);
            (output.size.height > 0.0
                && (sliced
                    || boxes.is_none_or(|column_height| output.size.height <= column_height))
                && margin_top.is_finite()
                && margin_bottom.is_finite())
            .then_some(())?;
            high += output.size.height + margin_top.abs() + margin_bottom.abs();
            room = true;
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                sized_leaf: true,
                sliced,
                slice_edges: own_slice_edges(tree, child, sliced, &layout),
                ..Paragraph::whole_box(output.size.height, margin_top, margin_bottom, None)
            }));
            continue;
        }
        let node = layout_node(tree, child);
        // Source whitespace between block elements has no formatting box.
        if node.kind() == NodeKind::Text && output.size.height == 0.0 && node.ifc.is_none() {
            paragraphs.push(None);
            continue;
        }
        // A box with no lines is a block the columns slice where they end, as
        // any block is (CSS Fragmentation 3, 4.4): its block size is one
        // extent that a column end cuts.
        // One that avoids breaks, or that a cut would paint wrong, goes whole
        // to a column that holds it.
        if sized != SizedBoxes::None
            && output.size.height > 0.0
            && lineless::is_sized_leaf(tree, child)
        {
            let sliced = lineless::slices_sized_leaf(tree, child);
            sized_leaf |= sliced;
            high += output.size.height + margin_top.abs() + margin_bottom.abs();
            let whole = Paragraph::whole_box(output.size.height, margin_top, margin_bottom, None);
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                opens: None,
                closes: false,
                sliced,
                sized_leaf: true,
                slice_edges: own_slice_edges(tree, child, sliced, &layout),
                ..whole
            }));
            continue;
        }
        // A box of lines with a height of its own is a block the columns slice
        // where they end, as one with no lines is, unless it avoids breaks or
        // a cut would paint it wrong: then it goes whole to a column that
        // holds it. Its lines must lie inside its height, or they would reach
        // past the piece that holds them, unless a column end may break
        // between them: then the lines past its height go on from the top of
        // the next column, below its last piece where they overflow it, as
        // they would in one column (Chromium).
        if sized == SizedBoxes::All && output.size.height > 0.0 && is_sized_paragraph(tree, child) {
            let lines = node.ifc.as_ref()?.lines.as_ref()?;
            let (before, after) = block_edges(&layout);
            let reach = lines
                .lines
                .last()
                .map(|line| line.block_offset() + line.block_size())?;
            // One with block margins goes whole to a column: the pages do
            // not yet place the pieces of its lines beside its margins.
            let sliced = margin_top == 0.0
                && margin_bottom == 0.0
                && lineless::slices_sized_leaf(tree, child);
            // A column end may break between the lines of a sliced box with
            // no padding or border above or below them, whose lines hold only
            // text: its pieces carry the lines and nothing placed on them. A
            // box that a relative offset moves keeps its lines together, as
            // the offset is carried across pages for the whole box.
            let breaks_lines = sliced
                && before == 0.0
                && after == 0.0
                && lines.lines.len() > 1
                && node.layout_position() == Position::Static
                && node.ifc.as_ref().is_some_and(|root| root.boxes.is_empty());
            if node.ifc_writing_mode() != Some(shodo::geometry::WritingMode::HorizontalTb)
                || !paragraph_boxes_are_atomic(tree, child)
                || multicol_subtree_has_float(tree, child)
                || node.has_before_or_after_content
                || !reach.is_finite()
                || before + reach + after > output.size.height + f32::EPSILON && !breaks_lines
                || !margin_top.is_finite()
                || !margin_bottom.is_finite()
            {
                return None;
            }
            high += output.size.height + margin_top.abs() + margin_bottom.abs();
            let whole = Paragraph::whole_box(
                output.size.height,
                margin_top,
                margin_bottom,
                Some(lines.lines.len()),
            );
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                opens: None,
                closes: false,
                sliced,
                slice_edges: own_slice_edges(tree, child, sliced, &layout),
                held_reach: before + reach,
                held_extents: lines
                    .lines
                    .iter()
                    .filter(|_| breaks_lines)
                    .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
                    .collect(),
                orphans: node.paragraph_orphans,
                widows: node.paragraph_widows,
                ..whole
            }));
            // The plan needs a paragraph, and this box holds lines, unlike one
            // with none.
            paragraph_count += 1;
            continue;
        }
        // A button is monolithic, so it goes whole to a column, with its
        // lines, wherever they are.
        if is_whole_button(tree, child) {
            (output.size.height > 0.0 && margin_top.is_finite() && margin_bottom.is_finite())
                .then_some(())?;
            let lines = layout_node(tree, child)
                .ifc
                .as_ref()
                .and_then(|root| root.lines.as_ref())
                .map(|lines| lines.lines.len());
            high += output.size.height + margin_top.abs() + margin_bottom.abs();
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                opens: None,
                closes: false,
                overflows: true,
                ..Paragraph::whole_box(output.size.height, margin_top, margin_bottom, lines)
            }));
            paragraph_count += 1;
            continue;
        }
        // A box that makes a formatting context of its own and holds one row
        // of lines has nowhere to break, so it goes whole to a column, with
        // what it holds. One that a column end could break inside is left to
        // the other strategies, which this planner does not cut.
        if let Some(column_height) = boxes
            && is_whole_formatting_context_box(tree, child)
        {
            (output.size.height > 0.0
                && output.size.height <= column_height
                && margin_top.is_finite()
                && margin_bottom.is_finite()
                && holds_one_row_of_lines(tree, child))
            .then_some(())?;
            high += output.size.height + margin_top.abs() + margin_bottom.abs();
            paragraphs.push(Some(Paragraph::whole_box(
                output.size.height,
                margin_top,
                margin_bottom,
                None,
            )));
            paragraph_count += 1;
            continue;
        }
        let empty = output.size.height == 0.0
            && node.ifc.as_ref().is_none_or(|root| {
                root.lines
                    .as_ref()
                    .is_none_or(|lines| lines.lines.is_empty())
            })
            && flow_children(tree, child).into_iter().all(|child| {
                tree.nodes[child].kind() == NodeKind::Text
                    && tree.nodes[child].layout.size.height == 0.0
            })
            && node
                .authored_writing_mode
                .is_none_or(|mode| !mode.is_vertical())
            && {
                let overflow = style_of(tree, child).overflow();
                overflow.x == Overflow::Visible && overflow.y == Overflow::Visible
            };
        // In the page stream, an empty `flow-root`, flex or grid container
        // starts a formatting context of its own, so its margins do not
        // collapse through it (CSS 2, 8.3.1): it stands in the flow as a box
        // with no height.
        if empty
            && sized == SizedBoxes::Leaves
            && takes_no_room(tree, child)
            && !is_right_aligned_in_parent(tree, child)
            && !refuses_break(node.break_before, forced)
            && !refuses_break(node.break_after, forced)
            && !node.has_before_or_after_content
            && margin_top.is_finite()
            && margin_bottom.is_finite()
            && starts_own_context_without_room(node)
        {
            has_empty = true;
            high += margin_top.abs() + margin_bottom.abs();
            paragraphs.push(Some(Paragraph::whole_box(
                0.0,
                margin_top,
                margin_bottom,
                None,
            )));
            continue;
        }
        // Floats that ride the lines of the paragraph go with them to their
        // columns (see `line_floats`).
        let floats = atomics
            .then(|| line_floats(tree, child))
            .flatten()
            .filter(|floats| !floats.is_empty());
        // In the page stream, a sized box with nothing in it and no block
        // size takes no room, as an empty box of `auto` height does: its
        // margins collapse through it (CSS 2, 8.3.1).
        let no_room = empty && sized == SizedBoxes::Leaves && takes_no_room(tree, child);
        if !(no_room || can_balance_paragraph_shape(tree, child, edges))
            || (!empty
                && !if floats.is_some() {
                    can_balance_paragraph_with_floats(tree, child, edges)
                } else if atomics {
                    can_balance_atomic_paragraph_shape(tree, child, edges)
                } else {
                    can_balance_single_paragraph_shape(tree, child, edges)
                })
            || !(matches!(node.display(), DisplayValue::Block | DisplayValue::ListItem)
                || node.display() == DisplayValue::FlowRoot && node.ifc.is_some())
            || is_right_aligned_in_parent(tree, child)
            || refuses_break(node.break_before, forced)
            || refuses_break(node.break_after, forced)
            || node.has_before_or_after_content
            || floats.is_none() && multicol_subtree_has_float(tree, child)
            || !margin_top.is_finite()
            || !margin_bottom.is_finite()
        {
            return None;
        }
        if empty {
            has_empty = true;
            high += margin_top.abs() + margin_bottom.abs();
            paragraphs.push(Some(Paragraph {
                break_before: false,
                avoids_before: false,
                opens: None,
                closes: false,
                sized_leaf: false,
                slice_edges: (0.0, 0.0),
                extents: Vec::new(),
                margin_top,
                margin_bottom,
                orphans: node.paragraph_orphans,
                widows: node.paragraph_widows,
                edge_start: 0.0,
                edge_end: 0.0,
                cloned: false,
                held_lines: None,
                held_reach: 0.0,
                held_extents: Vec::new(),
                overflows: false,
                sliced: false,
                avoids_break: false,
                own_height: None,
            }));
            continue;
        }
        let lines = node.ifc.as_ref()?.lines.as_ref()?;
        let extents: Vec<_> = lines
            .lines
            .iter()
            .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
            .collect();
        has_floats |= floats.is_some();
        let first = extents.first()?;
        let last = extents.last()?;
        let height = last.1 - first.0;
        if !height.is_finite() || height <= 0.0 {
            return None;
        }
        let (edge_start, edge_end) = block_edges(&layout);
        high += height + edge_start + edge_end + margin_top.abs() + margin_bottom.abs();
        paragraphs.push(Some(Paragraph {
            break_before: false,
            avoids_before: false,
            opens: None,
            closes: false,
            sized_leaf: false,
            slice_edges: (0.0, 0.0),
            extents,
            margin_top,
            margin_bottom,
            orphans: node.paragraph_orphans,
            widows: node.paragraph_widows,
            edge_start,
            edge_end,
            cloned: node.clones_box_decorations && edge_start + edge_end > 0.0,
            held_lines: None,
            held_reach: 0.0,
            held_extents: Vec::new(),
            overflows: false,
            sliced: false,
            avoids_break: matches!(
                node.break_inside,
                BreakInside::Avoid | BreakInside::AvoidColumn
            ),
            own_height: None,
        }));
        paragraph_count += 1;
    }
    if forced {
        // A forced break between two boxes comes before the second, and one
        // before the first box of a wrapper, or after its last, comes before
        // or after the wrapper (CSS Fragmentation 3, 3.1). White space
        // between them takes no part.
        let mut after = false;
        let mut avoided_after = false;
        let mut first = true;
        for index in 0..entries.len() {
            if paragraphs[index].is_none() {
                continue;
            }
            let node = layout_node(tree, entries[index].0);
            let role = flow.roles[index];
            match role {
                Role::Close => {
                    after |= node.break_after == BreakBetween::Column;
                    avoided_after |= avoids(node.break_after);
                    continue;
                }
                // The start of a wrapper takes the breaks before it with the
                // first box inside it, which looks back for them.
                Role::Open(_) => continue,
                Role::Box => {}
            }
            // The outermost wrapper that starts with this box.
            let mut start = index;
            let mut probe = index;
            // Whether a wrapper that starts with this box forces or avoids a
            // break before itself.
            let (mut wrapper_forces, mut wrapper_avoids) = (false, false);
            while let Some(previous) = probe.checked_sub(1) {
                probe = previous;
                match flow.roles[probe] {
                    Role::Open(_) => {
                        start = probe;
                        let before = layout_node(tree, entries[probe].0).break_before;
                        wrapper_forces |= before == BreakBetween::Column;
                        wrapper_avoids |= avoids(before);
                    }
                    _ if paragraphs[probe].is_none() => {}
                    _ => break,
                }
            }
            let forced_before =
                after || wrapper_forces || node.break_before == BreakBetween::Column;
            // The start of the flow has no break before it to avoid.
            let avoided_before =
                !first && (avoided_after || wrapper_avoids || avoids(node.break_before));
            paragraphs[start]
                .iter_mut()
                .for_each(|paragraph| paragraph.break_before |= forced_before);
            // The break before the wrappers that start with the box is the
            // one before the box: whichever of them a column end comes before
            // keeps clear of it.
            paragraphs[start..=index]
                .iter_mut()
                .flatten()
                .for_each(|paragraph| paragraph.avoids_before |= avoided_before);
            after = node.break_after == BreakBetween::Column;
            avoided_after = avoids(node.break_after);
            first = false;
        }
    }
    Some(Collected {
        paragraphs,
        paragraph_count,
        has_empty,
        high,
        room,
        sized_leaf,
        has_floats,
    })
}

/// Whether a box with `value` before or after it is left to the other
/// strategies: with `forced`, all but a forced column break, which Chromium
/// takes, as it does not take `always` inside columns, and a break between
/// columns that is avoided, which the fill keeps clear of.
fn refuses_break(value: BreakBetween, forced: bool) -> bool {
    sets_break_in_columns(value) && !(forced && (value == BreakBetween::Column || avoids(value)))
}

/// Whether `value` avoids a break between columns.
pub(super) fn avoids(value: BreakBetween) -> bool {
    matches!(value, BreakBetween::Avoid | BreakBetween::AvoidColumn)
}

/// What [`collect`] makes of the entries of a flow.
struct Collected {
    paragraphs: Vec<Option<Paragraph>>,
    /// How many of them hold lines.
    paragraph_count: usize,
    /// Whether one of them is an empty box, which only its margins stand for.
    has_empty: bool,
    /// A height that holds them all in one column.
    high: f32,
    /// Whether wrappers hold room besides their paragraphs: padding above or
    /// below their boxes, or a sized box with no lines.
    room: bool,
    /// Whether one of them is a sized box with no lines that the columns
    /// slice, outside any wrapper.
    sized_leaf: bool,
    /// Whether one of them holds floats that ride its lines.
    has_floats: bool,
}

#[derive(Clone, Copy, Default)]
struct Margins {
    positive: f32,
    negative: f32,
}

impl Margins {
    fn with(self, value: f32) -> Self {
        Self {
            positive: self.positive.max(value),
            negative: self.negative.min(value),
        }
    }

    fn value(self) -> f32 {
        self.positive + self.negative
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct FlowCursor {
    paragraph: usize,
    line: usize,
    /// The block size of the paragraph, a sized box with no lines, that the
    /// pages before took: the box goes on from there.
    offset: f32,
}

struct Chunk {
    /// Placements start at the resumed paragraph, so a page of a long group
    /// costs that page's paragraphs rather than the whole group's.
    group: Group,
    next: Option<FlowCursor>,
}

fn fill(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
    trailing_margin: bool,
) -> Option<Group> {
    let chunk = fill_chunk(
        paragraphs,
        context,
        height,
        FlowCursor::default(),
        trailing_margin,
    )?;
    chunk.next.is_none().then_some(chunk.group)
}

/// The least block size that the padding of a wrapper, `padding` tall, takes
/// at the top of a column together with what follows it, from
/// `paragraphs[start]` up to `paragraphs[close]`, the end of the wrapper: the
/// first lines that orphans keep together, or a box held whole, below the
/// margins that collapse above it and the padding of the wrappers it opens. A
/// box the columns slice takes the lines it holds, which stay in its first
/// piece. A wrapper that holds nothing takes the padding below it.
fn first_piece(paragraphs: &[Option<Paragraph>], padding: f32, start: usize, close: usize) -> f32 {
    let mut need = padding;
    let mut margins = Margins::default();
    let end = close.min(paragraphs.len().saturating_sub(1));
    for (index, paragraph) in paragraphs.iter().enumerate().take(end + 1).skip(start) {
        let Some(paragraph) = paragraph else {
            continue;
        };
        margins = margins.with(paragraph.margin_top);
        let Some(&(first_top, first_bottom)) = paragraph.extents.first() else {
            margins = margins.with(paragraph.margin_bottom);
            continue;
        };
        need = (need + margins.value()).max(0.0);
        margins = Margins::default();
        if index == close {
            return need + first_bottom - first_top;
        }
        if paragraph.opens.is_some() || paragraph.closes {
            // The padding of a wrapper inside, and below one that holds
            // nothing before it.
            need += first_bottom - first_top;
            margins = margins.with(paragraph.margin_bottom);
            continue;
        }
        if paragraph.sliced || paragraph.sized_leaf {
            // A box whose lines a column end may cut needs room for its
            // orphans only.
            let reach = match paragraph.held_extents.as_slice() {
                [] => paragraph.held_lines.map_or(0.0, |_| paragraph.held_reach),
                lines => lines[paragraph.orphans.clamp(1, lines.len()) - 1].1,
            };
            return need + reach;
        }
        let lines = paragraph.orphans.clamp(1, paragraph.extents.len());
        let mut piece = paragraph.edge_start + paragraph.extents[lines - 1].1 - first_top;
        if lines == paragraph.extents.len() || paragraph.cloned {
            piece += paragraph.edge_end;
        }
        return need + piece;
    }
    need
}

/// Where the border box of the wrapper that `paragraphs[open]` starts begins
/// in the columns `placements` fill from `resume`, which hold the entries up
/// to `close`, the one that ends it: where its first entry that takes room,
/// the padding above its first box or that box, starts. `None` when the
/// wrapper started before `resume`, or holds nothing that takes room.
fn wrapper_start(
    paragraphs: &[Option<Paragraph>],
    placements: &[Option<Placement>],
    open: usize,
    close: usize,
    resume: FlowCursor,
) -> Option<(usize, f32)> {
    // A wrapper the flow resumed inside started in an earlier fill.
    let started_here = open >= resume.paragraph;
    (open..close).filter(|_| started_here).find_map(|index| {
        paragraphs.get(index)?.as_ref()?.extents.first()?;
        let placement = placements
            .get(index.checked_sub(resume.paragraph)?)?
            .as_ref()?;
        Some((placement.first_column, placement.first_y))
    })
}

/// The room below the last line of `last`, which is `paragraphs[index]`, that
/// stays with it: the padding below the wrappers that end right after it,
/// with the margins between, which collapse as they do in the columns.
fn closing_room(paragraphs: &[Option<Paragraph>], index: usize, last: &Paragraph) -> f32 {
    let mut margins = Margins::default().with(last.margin_bottom);
    let mut room = 0.0;
    for paragraph in paragraphs
        .get(index + 1..)
        .unwrap_or_default()
        .iter()
        .flatten()
    {
        if paragraph.closes {
            room += margins.with(paragraph.margin_top).value() + paragraph.extents[0].1
                - paragraph.extents[0].0;
            margins = Margins::default().with(paragraph.margin_bottom);
        } else if paragraph.sliced && paragraph.opens.is_none() && paragraph.is_edge() {
            // The end of a box that starts a formatting context takes no
            // room, and the margins inside it, which a column end would cut,
            // stay apart from the ones after it.
            margins = Margins::default().with(paragraph.margin_bottom);
        } else if paragraph.extents.is_empty() && paragraph.opens.is_none() {
            margins = margins
                .with(paragraph.margin_top)
                .with(paragraph.margin_bottom);
        } else {
            break;
        }
    }
    f32::max(room, 0.0)
}

/// [`fill`] that places even a remainder below a layout unit that a sliced box
/// leaves past a column end in the next column, which [`fill`] drops as
/// rounding.
fn fill_strictly(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
) -> Option<Group> {
    let chunk = fill_chunk_with(
        paragraphs,
        context,
        height,
        FlowCursor::default(),
        false,
        true,
        false,
        true,
    )?;
    chunk.next.is_none().then_some(chunk.group)
}

/// Fill columns of `height` from `resume`. The margin below the last
/// paragraph adds to the height used when `trailing_margin` is set; without
/// it, the margin ends with the content, as it does at a break.
fn fill_chunk(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
    resume: FlowCursor,
    trailing_margin: bool,
) -> Option<Chunk> {
    fill_chunk_with(
        paragraphs,
        context,
        height,
        resume,
        trailing_margin,
        false,
        false,
        false,
    )
}

/// [`fill_chunk`] that, when `strict` is set, places a remainder below a
/// layout unit that a sliced box leaves past a column end in the next column,
/// which it drops as rounding otherwise. With `follows_content`, content on
/// the page comes before the first column, so a break before the columns is
/// left: a paragraph that avoids breaks inside it and that the first column
/// cannot hold fails the fill, and the columns go on at the next page.
///
/// A column end that falls where a break is avoided
/// ([`Paragraph::avoids_before`]) moves up to the last break before it in
/// its column that nothing avoids, as [`movable_break`] finds it: the box
/// after a break between boxes starts the next column, and the margins above
/// it are cut, as at any unforced break, and the line after a break between
/// lines starts it (CSS Fragmentation 3, 4.4). A break between lines that
/// leaves fewer lines than orphans or widows ask for is taken only when no
/// other break is left. With no such break at all, the column ends where it
/// would, unless the fill is a `trial` of balanced columns, which fails
/// instead, so that taller columns keep the break clear, as Chromium balances
/// them.
#[allow(clippy::too_many_arguments)]
fn fill_chunk_with(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
    resume: FlowCursor,
    trailing_margin: bool,
    strict: bool,
    follows_content: bool,
    trial: bool,
) -> Option<Chunk> {
    // The breaks a column end moved up to, as `Moved` lists them.
    let mut moved: Moved = Vec::new();
    // The fill moves the column ends inside the chunk as it goes. The one
    // that ends its last column, which only the end of the fill shows, takes
    // another fill, at most one for each column of the chunk, as each moves
    // a break that no fill moved before.
    loop {
        let chunk = fill_chunk_once(
            paragraphs,
            context,
            height,
            resume,
            trailing_margin,
            strict,
            follows_content,
            trial,
            &mut moved,
        )?;
        let Some(next) = chunk.next.filter(|next| {
            next.paragraph > resume.paragraph
                && avoids_break_before(paragraphs, next.paragraph, &moved)
        }) else {
            return Some(chunk);
        };
        let end = next.paragraph;
        // The last column ends before the box, or the box went on from the
        // column it was to start in to the last one, which cuts it.
        let column = if next.line == 0 {
            last_column_of(&chunk)
        } else {
            chunk.group.placements[end - resume.paragraph]
                .as_ref()
                .filter(|placement| placement.first_column > placement.entry_column)
                .map(|placement| placement.entry_column)
        };
        let Some(column) = column else {
            return Some(chunk);
        };
        match movable_break(
            paragraphs,
            &chunk.group.placements,
            resume,
            end,
            column,
            &moved,
        ) {
            Some(at) => note_moved(&mut moved, at),
            // The column end stays where it falls, unless the fill is a trial.
            None => return (!trial).then_some(chunk),
        }
    }
}

/// Whether a break before the entry `index` is avoided
/// ([`Paragraph::avoids_before`]) and nothing forces one there, the entry
/// taking room in its column.
fn avoids_break_before(
    paragraphs: &[Option<Paragraph>],
    index: usize,
    moved: &[(usize, usize)],
) -> bool {
    paragraphs
        .get(index)
        .and_then(Option::as_ref)
        .is_some_and(|box_| {
            box_.avoids_before && !breaks_before(box_, index, moved) && takes_room(box_)
        })
}

/// Whether a break comes before the entry `index`, forced or moved up there.
fn breaks_before(paragraph: &Paragraph, index: usize, moved: &[(usize, usize)]) -> bool {
    paragraph.break_before || moved.binary_search(&(index, 0)).is_ok()
}

/// Whether `paragraph` has lines or a height of its own, rather than being
/// the start or end of a wrapper with no padding, or an empty box.
fn takes_room(paragraph: &Paragraph) -> bool {
    !paragraph.extents.is_empty() && !paragraph.is_edge()
}

/// The breaks a column end moved up to, sorted: `(index, 0)` is a break
/// before the entry `index`, which starts the next column as after a forced
/// break, without the margins above the entry, and `(index, line)` a break
/// before the line `line` of the paragraph `index`.
type Moved = Vec<(usize, usize)>;

/// Adds the break `at` to the sorted breaks `moved`.
fn note_moved(moved: &mut Moved, at: (usize, usize)) {
    if let Err(slot) = moved.binary_search(&at) {
        moved.insert(slot, at);
    }
}

/// The line of the paragraph `index` that a column end moved up before,
/// after the line `start` and before the line `end`.
fn moved_line(moved: &[(usize, usize)], index: usize, start: usize, end: usize) -> Option<usize> {
    let first = moved.partition_point(|&at| at <= (index, start));
    moved
        .get(first)
        .filter(|&&(entry, line)| entry == index && line < end)
        .map(|&(_, line)| line)
}

/// The last break before the entry `end` in its `column`, placed as
/// `placements` from `resume` on, that nothing avoids, which a column end
/// before `end` may move up to, as [`Moved`] lists breaks. The break follows
/// content in the column. One before a box goes before a box that the column
/// end has not cut and that follows no padding of a wrapper, which goes on
/// with the box. One between two lines of a plain paragraph in the column
/// leaves at least one line on either side. A break that leaves
/// the orphans and widows of the paragraph comes first; one that leaves
/// fewer is taken only when there is none, as Chromium takes a break that
/// violates orphans or widows rather than one that is avoided.
fn movable_break(
    paragraphs: &[Option<Paragraph>],
    placements: &[Option<Placement>],
    resume: FlowCursor,
    end: usize,
    column: usize,
    moved: &[(usize, usize)],
) -> Option<(usize, usize)> {
    let placement = |index: usize| {
        placements
            .get(index.checked_sub(resume.paragraph)?)?
            .as_ref()
    };
    let movable = |index: usize| {
        index > resume.paragraph
            && paragraphs[index].as_ref().is_some_and(|paragraph| {
                !paragraph.avoids_before
                    && !breaks_before(paragraph, index, moved)
                    && !paragraph.closes
            })
            && !follows_padding(paragraphs, index)
            && placement(index).is_some_and(|placement| {
                placement.entry_column == column && placement.first_column == column
            })
    };
    // The last break between lines that leaves fewer lines than the orphans
    // or widows of their paragraph.
    let mut short = None;
    let mut candidate = None;
    for index in (resume.paragraph..end).rev() {
        let Some(placement) =
            placement(index).filter(|_| paragraphs[index].as_ref().is_some_and(takes_room))
        else {
            continue;
        };
        if placement.last_column < column {
            break;
        }
        if candidate.is_some() {
            // Content comes before the break in its column.
            return candidate;
        }
        if placement.first_column < column {
            break;
        }
        if let Some(paragraph) = paragraphs[index]
            .as_ref()
            .filter(|paragraph| breaks_between_lines(paragraph, placement, index, resume))
        {
            let line_count = paragraph.extents.len();
            // A break the column end moved to before cuts the paragraph, which
            // then lies in two columns; none is taken twice.
            let fresh = |&line: &usize| moved.binary_search(&(index, line)).is_err();
            for line in (1..line_count).rev().filter(fresh) {
                if line >= paragraph.orphans && line_count - line >= paragraph.widows {
                    return Some((index, line));
                }
                short = short.or(Some((index, line)));
            }
        }
        if movable(index) {
            candidate = Some((index, 0));
        }
    }
    short
}

/// Whether a column end may move up between two lines of `paragraph`, the
/// entry `index` placed as `placement`: a paragraph of lines with no piece of
/// its own, which nothing avoids breaking inside, which lies in one column
/// and which the chunk holds from its first line. Chromium moves no column
/// end between the lines of a paragraph that goes on from an earlier column.
fn breaks_between_lines(
    paragraph: &Paragraph,
    placement: &Placement,
    index: usize,
    resume: FlowCursor,
) -> bool {
    paragraph.extents.len() > 1
        && (index > resume.paragraph || resume.line == 0 && resume.offset <= 0.0)
        && !paragraph.avoids_break
        && !paragraph.overflows
        && !paragraph.sliced
        && paragraph.held_lines.is_none()
        && paragraph.opens.is_none()
        && !paragraph.closes
        && !placement.sliced
        && placement.first_column == placement.last_column
}

/// Whether the entry `index` comes right after the padding above the first
/// box of a wrapper, through entries that take no room, such as the starts of
/// wrappers with no padding.
fn follows_padding(paragraphs: &[Option<Paragraph>], index: usize) -> bool {
    for previous in paragraphs[..index].iter().rev() {
        match previous {
            None => {}
            Some(previous) if previous.extents.is_empty() || previous.is_edge() => {}
            Some(previous) => return previous.opens.is_some(),
        }
    }
    false
}

/// The last column that `chunk` placed content in.
fn last_column_of(chunk: &Chunk) -> Option<usize> {
    chunk
        .group
        .placements
        .iter()
        .flatten()
        .map(|placement| placement.last_column)
        .max()
}

/// What a fill keeps from one entry to the next.
#[derive(Clone, Copy)]
struct FillState {
    column: usize,
    cursor: f32,
    pending_margin: Margins,
    maximum: f32,
    overflowed: bool,
    column_has_content: bool,
    empty_box_column: Option<usize>,
    cut_margins: bool,
}

/// One fill of [`fill_chunk_with`], which starts a column at each of the
/// breaks `moved`. A column end inside the chunk that falls where a break is
/// avoided moves up as it is placed: the fill adds the break it moves to to
/// `moved` and goes on again from the box that holds or follows it, so a fill
/// places each entry at most once for each column end that moves past it. A
/// `trial` fails at a column end that cannot move.
#[allow(clippy::too_many_arguments)]
fn fill_chunk_once(
    paragraphs: &[Option<Paragraph>],
    context: FragmentationContext,
    height: f32,
    resume: FlowCursor,
    trailing_margin: bool,
    strict: bool,
    follows_content: bool,
    trial: bool,
    moved: &mut Moved,
) -> Option<Chunk> {
    let mut placements: Vec<Option<Placement>> = Vec::new();
    let mut column = 0usize;
    let mut cursor = 0.0f32;
    let mut pending_margin = Margins::default();
    let mut maximum = 0.0f32;
    // A monolithic box that runs past the end of its column.
    let mut overflowed = false;
    let mut column_has_content = false;
    // The column that last took an empty box, which a forced break after it
    // leaves behind as it does content.
    let mut empty_box_column = None;
    // The margins that adjoin through empty boxes and the paragraph after them
    // were cut at a break, and stay cut until that paragraph.
    let mut cut_margins = resume != FlowCursor::default()
        && paragraphs.get(resume.paragraph).is_some_and(|resumed| {
            resumed
                .as_ref()
                .is_some_and(|box_| box_.extents.is_empty() && !box_.break_before)
        });
    // The state of the fill before each entry it placed, from which it goes
    // on again when a column end moves up before one of them.
    let mut checkpoints: Vec<FillState> = Vec::new();
    let mut next = resume.paragraph;
    // Column ends before this entry stay where they are.
    let mut unchecked = resume.paragraph + 1;
    loop {
        // A column end before the entry just placed, which a break is
        // avoided before, moves up to the last break before it in its column
        // that nothing avoids.
        if let Some(end) = next.checked_sub(1).filter(|&end| end >= unchecked) {
            unchecked = next;
            let avoided_column = placements
                .last()
                .and_then(Option::as_ref)
                .filter(|placement| {
                    placement.first_column > placement.entry_column
                        && avoids_break_before(paragraphs, end, moved)
                })
                .map(|placement| placement.entry_column);
            if let Some(avoided_column) = avoided_column {
                match movable_break(paragraphs, &placements, resume, end, avoided_column, moved) {
                    Some(at) => {
                        let index = at.0;
                        let slot = index - resume.paragraph;
                        FillState {
                            column,
                            cursor,
                            pending_margin,
                            maximum,
                            overflowed,
                            column_has_content,
                            empty_box_column,
                            cut_margins,
                        } = checkpoints[slot];
                        placements.truncate(slot);
                        checkpoints.truncate(slot);
                        note_moved(moved, at);
                        (next, unchecked) = (index, index);
                        continue;
                    }
                    None if trial => return None,
                    None => {}
                }
            }
        }
        let Some(paragraph) = paragraphs.get(next) else {
            break;
        };
        let paragraph_index = next;
        next += 1;
        checkpoints.push(FillState {
            column,
            cursor,
            pending_margin,
            maximum,
            overflowed,
            column_has_content,
            empty_box_column,
            cut_margins,
        });
        placements.push(None);
        let slot = placements.len() - 1;
        let Some(paragraph) = paragraph else {
            continue;
        };
        let (initial_line, initial_offset) = if paragraph_index == resume.paragraph {
            (resume.line, resume.offset)
        } else {
            (0, 0.0)
        };
        // A column end moved up before the entry is a break as a forced one
        // is, which cuts the margin above the entry too.
        let moved_here = moved.binary_search(&(paragraph_index, 0)).is_ok();
        let break_before = paragraph.break_before || moved_here;
        let margin_top = if moved_here {
            0.0
        } else {
            paragraph.margin_top
        };
        // A forced break after content, an empty box included, starts the
        // next column, and the margins before it are cut (CSS Fragmentation
        // 3, 5.2).
        if break_before
            && initial_line == 0
            && initial_offset <= 0.0
            && (column_has_content || empty_box_column == Some(column))
        {
            maximum = maximum.max(cursor);
            column = column.checked_add(1)?;
            if column >= context.column_count {
                return Some(Chunk {
                    group: finish_group(placements, height),
                    next: Some(FlowCursor {
                        paragraph: paragraph_index,
                        line: 0,
                        offset: 0.0,
                    }),
                });
            }
            cursor = 0.0;
            column_has_content = false;
            pending_margin = Margins::default();
            cut_margins = false;
        }
        let (entry_column, entry_y) = (column, cursor);
        // An unforced break discards the margin above the paragraph it ends
        // up before, so a paragraph resumed from its start has none either,
        // unless a forced break came before it, which keeps the margin.
        let at_resumed_start =
            paragraph_index == resume.paragraph && resume != FlowCursor::default() && !break_before;
        let mut adjoining = if cut_margins && !break_before {
            Margins::default()
        } else {
            pending_margin.with(if initial_line == 0 && !at_resumed_start {
                margin_top
            } else {
                0.0
            })
        };
        let mut top = cursor + adjoining.value();
        if paragraph.extents.is_empty() {
            // An empty box takes no room, but its margins put it below the
            // lines before it, and a place past the end of the column is an
            // unforced break: the box starts the next column, and the margins
            // adjoining through it are cut.
            if top > height + f32::EPSILON && column_has_content {
                maximum = maximum.max(cursor);
                column = column.checked_add(1)?;
                if column >= context.column_count {
                    return Some(Chunk {
                        group: finish_group(placements, height),
                        next: Some(FlowCursor {
                            paragraph: paragraph_index,
                            line: 0,
                            offset: 0.0,
                        }),
                    });
                }
                cursor = 0.0;
                top = 0.0;
                column_has_content = false;
                cut_margins = true;
                adjoining = Margins::default();
            }
            empty_box_column = Some(column);
            // Retain both extrema across empty boxes: collapsing their summed
            // margins again would lose the negative member of the chain.
            pending_margin = if cut_margins {
                Margins::default()
            } else {
                adjoining.with(paragraph.margin_bottom)
            };
            placements[slot] = Some(Placement {
                first_column: column,
                first_y: top,
                first_height: 0.0,
                last_column: column,
                last_y: cursor + pending_margin.value(),
                fragments: Vec::new(),
                entry_column,
                entry_y,
                sliced: false,
                moved_whole: false,
                content_end: None,
                overflow_column: None,
            });
            continue;
        }
        cut_margins = false;
        if let Some(close) = paragraph.opens {
            // The padding of a wrapper and the first piece of what it holds
            // go together, unless no other break leaves room for them.
            let need = first_piece(
                paragraphs,
                paragraph.extents[0].1 - paragraph.extents[0].0,
                paragraph_index + 1,
                close,
            );
            if top + need > height + f32::EPSILON {
                if column_has_content && need <= height + f32::EPSILON {
                    // The column breaks before the wrapper, which cuts the
                    // margin above it.
                    maximum = maximum.max(cursor);
                    column = column.checked_add(1)?;
                    if column >= context.column_count {
                        return Some(Chunk {
                            group: finish_group(placements, height),
                            next: Some(FlowCursor {
                                paragraph: paragraph_index,
                                line: 0,
                                offset: 0.0,
                            }),
                        });
                    }
                    top = 0.0;
                    column_has_content = false;
                } else if strict {
                    // Balanced columns grow rather than break below the
                    // padding.
                    return None;
                }
            }
        }
        // Boxes that overflow the height of a wrapper go on in the columns
        // they reach, and the wrapper ends where its height ends, with what
        // follows it from there (Chromium).
        if let Some(own) = paragraph.own_height
            && let Some((start_column, start_y)) =
                wrapper_start(paragraphs, &placements, own.open, paragraph_index, resume)
            && height > 0.0
        {
            let content = own.height - own.end;
            let taken = (column - start_column) as f32 * height + top - start_y;
            if taken > content + SLICE_MIN_ROOM {
                // The overflow still takes room in the column it ends in.
                maximum = maximum.max(cursor);
                let reach = start_y + content;
                let columns = ((reach / height).ceil() as usize).saturating_sub(1);
                column = start_column + columns;
                top = reach - columns as f32 * height;
                cursor = top;
                column_has_content = true;
            }
        }
        if paragraph.sliced && paragraph.is_edge() {
            // An edge with no height, which only keeps the margins on either
            // side of it apart, stays where the margins above put it. Past the
            // end of a column that holds content, it is an unforced break, as
            // an empty box is: the edge starts the next column, and the
            // margins after the end of a box that adjoin it there are cut. The
            // first box after the start of one keeps its margin, which the
            // edge keeps apart from the break.
            if top > height + f32::EPSILON && column_has_content {
                maximum = maximum.max(cursor);
                column = column.checked_add(1)?;
                if column >= context.column_count {
                    return Some(Chunk {
                        group: finish_group(placements, height),
                        next: Some(FlowCursor {
                            paragraph: paragraph_index,
                            line: 0,
                            offset: 0.0,
                        }),
                    });
                }
                top = 0.0;
                column_has_content = false;
                cut_margins = paragraph.opens.is_none();
            }
            cursor = top;
            pending_margin = if cut_margins {
                Margins::default()
            } else {
                Margins::default().with(paragraph.margin_bottom)
            };
            placements[slot] = Some(Placement {
                first_column: column,
                first_y: top,
                first_height: 0.0,
                last_column: column,
                last_y: cursor + pending_margin.value(),
                fragments: vec![MulticolTextFragment {
                    line_start: 0,
                    line_end: 1,
                    fragmentainer: column,
                    x: 0.0,
                    y: 0.0,
                }],
                entry_column,
                entry_y,
                sliced: true,
                moved_whole: false,
                content_end: None,
                overflow_column: None,
            });
            continue;
        }
        if paragraph.sliced {
            let total = paragraph.extents[0].1 - paragraph.extents[0].0;
            // A box that an earlier page cut goes on with what is left of it.
            let mut left = total - initial_offset;
            // The end of a wrapper with a height of its own takes what its
            // height leaves of the columns since the wrapper started, so a
            // gap that a column end left above a line inside it shortens it.
            // A wrapper whose boxes reach past that height ends below them,
            // with the padding and border below them.
            if let Some(own) = paragraph.own_height
                && let Some((start_column, start_y)) =
                    wrapper_start(paragraphs, &placements, own.open, paragraph_index, resume)
            {
                let taken = (column - start_column) as f32 * height + top - start_y;
                left = (own.height - taken).max(own.end);
            }
            // In columns of a definite height, which go on in overflow
            // columns, the padding below the last box of a wrapper goes
            // whole to the next column when the rest of this one is too short
            // for it, as the edge below a paragraph's last line does
            // (Chromium). Balanced columns grow instead.
            // Padding taller than a column stays whole there, overflowing
            // its end, as the edge below a paragraph's last line does.
            let moved_whole = paragraph.closes
                && context.column_count == usize::MAX
                && column_has_content
                && top + left > height + f32::EPSILON;
            if moved_whole {
                // These columns go on past the last one, so there is always
                // a next column.
                maximum = maximum.max(cursor);
                column = column.checked_add(1)?;
                top = 0.0;
                column_has_content = false;
            }
            let mut fragments: Vec<MulticolTextFragment> = Vec::new();
            let (mut first_column, mut first_y, mut first_height) = (column, top, 0.0);
            // The lines that earlier pieces of the box hold.
            let mut placed_lines = 0;
            loop {
                let room = height - top;
                // A column that the content before the box fills to its end
                // holds no piece of it. A remainder below one layout unit is
                // rounding left by balancing, not room.
                let lines = piece_lines(
                    paragraph,
                    placed_lines,
                    (room, height),
                    column_has_content,
                    strict,
                )?;
                // A column end that would fall inside the box's own
                // block-end border and padding falls where its content ends
                // instead, and they go on alone at the top of the next
                // column, when it holds them.
                // Only the first piece on a page ends early, the first one of
                // the box or the one that goes on from an earlier page: the
                // pieces after it fill their columns, as their painting
                // assumes.
                let (leading, trailing) = paragraph.slice_edges;
                let ends_early = fragments.is_empty()
                    && left - room >= SLICE_MIN_ROOM
                    && left - room < trailing
                    && left - trailing > f32::EPSILON
                    && trailing <= height;
                // Where that leaves the break right below the last line of
                // the box, it is a break between the line and the edge below
                // it, which comes last: the box goes on whole to the next
                // column when content before it gives the break a place.
                // So does a box below content whose border and padding above
                // its content leave none of it room in this column.
                let moves_whole = fragments.is_empty()
                    && column_has_content
                    && left - room >= SLICE_MIN_ROOM
                    && (room <= leading + f32::EPSILON
                        || ends_early
                            && paragraph.held_lines.is_some()
                            && left - trailing <= paragraph.held_reach + f32::EPSILON);
                if let Some(line_end) = lines
                    && (room >= SLICE_MIN_ROOM || top <= 0.0)
                    && !moves_whole
                {
                    // A box cut into more pieces than the budget, or that a
                    // column too short for it to shrink cannot hold, is left
                    // to the other strategies.
                    if fragments.len() >= MAX_SLICED_PIECES {
                        return None;
                    }
                    let used = if moved_whole {
                        left
                    } else if ends_early {
                        left - trailing
                    } else {
                        left.min(room)
                    };
                    overflowed |= used > room + f32::EPSILON;
                    if fragments.is_empty() {
                        (first_column, first_y, first_height) = (column, top, used);
                    }
                    // The lines a column end cuts off a piece go to the top of
                    // the next column, with the next piece.
                    let line_start = if paragraph.held_lines.is_none() {
                        0
                    } else {
                        placed_lines
                    };
                    placed_lines = line_end;
                    fragments.push(MulticolTextFragment {
                        line_start,
                        line_end,
                        fragmentainer: column,
                        x: context.column_offset_x(column) - context.column_offset_x(first_column),
                        y: top - first_y,
                    });
                    left -= used;
                    cursor = top + used;
                    maximum = maximum.max(cursor);
                    // A strict fill takes even such a remainder to the next
                    // column, so that a taller trial never needs more columns.
                    // Lines that the pieces so far leave over go on to the
                    // next column with what is left of the box, however
                    // little; with none left, they would need a column past
                    // its end, and taller columns hold them.
                    let lines_left = placed_lines < paragraph.held_extents.len();
                    if lines_left && left <= 0.0 {
                        return None;
                    }
                    if left < SLICE_MIN_ROOM && (!strict || left <= 0.0) && !lines_left {
                        break;
                    }
                }
                let Some(next_column) = column
                    .checked_add(1)
                    .filter(|&next| next < context.column_count)
                else {
                    // A sized box with no lines goes on at the next page from
                    // where this one ends it, as a stream that stops at its
                    // last column resumes it there. A box of other kinds
                    // cannot resume in the middle, so running out of columns
                    // fails the plan.
                    if !paragraph.sized_leaf || paragraph.held_lines.is_some() {
                        return None;
                    }
                    placements[slot] = Some(Placement {
                        first_column,
                        first_y,
                        first_height,
                        last_column: column,
                        last_y: cursor,
                        fragments,
                        entry_column,
                        entry_y,
                        sliced: true,
                        moved_whole: false,
                        content_end: None,
                        overflow_column: None,
                    });
                    return Some(Chunk {
                        group: finish_group(placements, height),
                        next: Some(FlowCursor {
                            paragraph: paragraph_index,
                            line: 0,
                            offset: total - left,
                        }),
                    });
                };
                column = next_column;
                top = 0.0;
                column_has_content = false;
            }
            column_has_content = true;
            pending_margin = Margins::default().with(paragraph.margin_bottom);
            placements[slot] = Some(Placement {
                first_column,
                first_y,
                first_height,
                last_column: column,
                last_y: cursor + pending_margin.value(),
                fragments,
                entry_column,
                entry_y,
                sliced: true,
                moved_whole,
                content_end: None,
                overflow_column: None,
            });
            continue;
        }
        let mut start = initial_line;
        let mut fragments = Vec::new();
        let mut first_column = column;
        let mut first_y = top;
        let mut first_height = 0.0;
        let line_count = paragraph.extents.len();
        while start < line_count {
            // The padding and border above the first line sit in the piece
            // that holds it, and those below the last line in the piece that
            // holds that; cloned ones sit in every piece.
            let lead = if start == 0 || paragraph.cloned {
                paragraph.edge_start
            } else {
                0.0
            };
            let tail = if paragraph.cloned {
                paragraph.edge_end
            } else {
                0.0
            };
            let origin = paragraph.extents[start].0;
            let available = height - top;
            let mut end = start
                + paragraph.extents[start..].partition_point(|extent| {
                    extent.1 - origin + lead + tail <= available + f32::EPSILON
                });
            // The last line stays with the edge below it, and with the
            // padding below the wrappers it ends: when the edge does not fit
            // after it, the line goes to the next column, to be followed there
            // by the edge, so that no break falls between the last line and
            // the bottom padding or border.
            let held_with_edge = end == line_count
                && paragraph.extents[line_count - 1].1 - origin
                    + lead
                    + paragraph.edge_end
                    + closing_room(paragraphs, paragraph_index, paragraph)
                    > available + f32::EPSILON;
            if held_with_edge {
                end -= 1;
            }
            let remaining = line_count - end;
            if remaining > 0 {
                let fitting = end;
                end = end.min(paragraph.widows_cut());
                let minimum = if start == 0 {
                    paragraph.orphans
                } else {
                    paragraph.orphans.max(paragraph.widows)
                };
                if end.saturating_sub(start) < minimum {
                    // A paragraph with padding or border has no other path
                    // that places its edges, so in a column with nothing
                    // else the lines that fit stay and orphans and widows
                    // yield, as no later column would do better.
                    // Balanced columns that could grow keep the orphans of
                    // its first piece, and yield only the widows (Chromium).
                    let decorated = (paragraph.edge_start > 0.0 || paragraph.edge_end > 0.0)
                        && !(strict && start == 0 && fitting < paragraph.orphans);
                    // Orphans and widows also yield when the edge below the
                    // last line leaves no other break, as in Chromium.
                    end = if decorated && !column_has_content && fitting > start {
                        fitting
                    } else {
                        relaxed_piece_end(paragraph, start, fitting, height)
                            .or((held_with_edge && fitting > start).then_some(fitting))
                            .unwrap_or(start)
                    };
                }
            }
            // A column end moved up between two lines ends the column there.
            if let Some(line) = moved_line(moved, paragraph_index, start, end) {
                end = line;
            }
            // A paragraph that avoids breaks inside it goes on whole to the
            // next column when this one, below what comes before it, is too
            // short for it, however tall it is: the break before it is the
            // one that avoids breaking inside it (Chromium).
            // So does one in the first column of a page below other content,
            // which goes on at the next page with the columns.
            let avoided = paragraph.avoids_break
                && start == 0
                && end < line_count
                && (column_has_content || follows_content && column == 0);
            if avoided {
                end = start;
            }
            // A monolithic box taller than an empty column stays there whole.
            // One that fits a column, but not below its top margin, goes to
            // the next column, where the break cuts the margin (Chromium).
            let below_margin = paragraph.overflows
                && top > 0.0
                && paragraph.extents[line_count - 1].1 - origin + lead + paragraph.edge_end
                    <= height + f32::EPSILON;
            if end <= start && paragraph.overflows && !column_has_content && !below_margin {
                end = line_count;
                overflowed = true;
            }
            // The last line and the edge below it do not fit one column
            // together, and nothing comes before the line in its column, so
            // no break is left that the columns could take instead: they
            // break between the line and the edge, which goes on alone at the
            // top of the next column (Chromium). The padding below the
            // wrappers that end with the paragraph follows as entries of its
            // own. Balanced columns grow instead.
            let edge_alone = end <= start
                && !avoided
                && held_with_edge
                && !column_has_content
                && !paragraph.cloned
                && !strict;
            // The edge of the paragraph itself may fit below the line, and
            // only the padding of the wrappers after it not: the edge then
            // stays with the line.
            let edge_split = edge_alone
                && paragraph.extents[line_count - 1].1 - origin + lead + paragraph.edge_end
                    > available + f32::EPSILON;
            if edge_alone {
                end = line_count;
            }
            if end <= start {
                // An unforced break at a block boundary discards both adjoining
                // margins. A too-tall paragraph at an empty column fails this trial.
                if start != 0 || (!column_has_content && !below_margin) {
                    return None;
                }
                maximum = maximum.max(cursor);
                column = column.checked_add(1)?;
                if column >= context.column_count {
                    return Some(Chunk {
                        group: finish_group(placements, height),
                        next: Some(FlowCursor {
                            paragraph: paragraph_index,
                            line: start,
                            offset: 0.0,
                        }),
                    });
                }
                top = 0.0;
                column_has_content = false;
                first_column = column;
                first_y = top;
                continue;
            }
            let trail = if end == line_count && !edge_split || paragraph.cloned {
                paragraph.edge_end
            } else {
                0.0
            };
            let used = paragraph.extents[end - 1].1 - origin + lead + trail;
            if fragments.is_empty() {
                first_height = used;
            }
            fragments.push(MulticolTextFragment {
                line_start: start,
                line_end: paragraph.held_lines.unwrap_or(end),
                fragmentainer: column,
                x: context.column_offset_x(column) - context.column_offset_x(first_column),
                // Lines are measured from the content box, which lies below
                // the edge above them in the piece that holds the first line
                // only, or in every piece when the edges are cloned.
                y: top
                    - first_y
                    - if start == 0 || paragraph.cloned {
                        0.0
                    } else {
                        paragraph.edge_start
                    },
            });
            cursor = top + used;
            column_has_content = true;
            maximum = maximum.max(cursor);
            start = end;
            if edge_split {
                // The piece that holds the edge alone holds no line.
                column = column
                    .checked_add(1)
                    .filter(|&next| next < context.column_count)?;
                fragments.push(MulticolTextFragment {
                    line_start: line_count,
                    line_end: line_count,
                    fragmentainer: column,
                    x: context.column_offset_x(column) - context.column_offset_x(first_column),
                    y: -first_y - paragraph.edge_start,
                });
                cursor = paragraph.edge_end;
                maximum = maximum.max(cursor);
                // An edge taller than a column stays whole there,
                // overflowing its end, as a monolithic box does.
                overflowed |= cursor > height + f32::EPSILON;
            }
            if start < line_count {
                column = column.checked_add(1)?;
                if column >= context.column_count {
                    placements[slot] = Some(Placement {
                        first_column,
                        first_y,
                        first_height,
                        last_column: column - 1,
                        last_y: cursor,
                        fragments,
                        entry_column,
                        entry_y,
                        sliced: false,
                        moved_whole: false,
                        content_end: None,
                        overflow_column: None,
                    });
                    return Some(Chunk {
                        group: finish_group(placements, height),
                        next: Some(FlowCursor {
                            paragraph: paragraph_index,
                            line: start,
                            offset: 0.0,
                        }),
                    });
                }
                top = 0.0;
                column_has_content = false;
            }
        }
        pending_margin = Margins::default().with(paragraph.margin_bottom);
        placements[slot] = Some(Placement {
            first_column,
            first_y,
            first_height,
            last_column: column,
            last_y: cursor + pending_margin.value(),
            fragments,
            entry_column,
            entry_y,
            sliced: false,
            moved_whole: false,
            content_end: None,
            overflow_column: None,
        });
    }
    let used = maximum.max(if trailing_margin {
        cursor + pending_margin.value()
    } else {
        cursor
    });
    (used <= height + f32::EPSILON || overflowed).then(|| Chunk {
        group: finish_group(placements, used.min(height)),
        next: None,
    })
}

/// Where a piece that starts at line `start` ends when orphans and widows
/// leave it too short, `fitting` lines being all the column holds. Orphans
/// win over widows: the piece keeps at least `orphans` lines, and the break
/// moves up toward the widows only that far. A paragraph whose orphans and
/// widows cannot both be honored thus splits where its lines allow instead of
/// moving whole to the next column. `None` when the lines that fit do not hold
/// the orphans.
///
/// A continued piece ignores widows that no break inside it can honor: the
/// last lines they ask for begin at or before its start, or do not fit one
/// column together.
fn relaxed_piece_end(
    paragraph: &Paragraph,
    start: usize,
    fitting: usize,
    height: f32,
) -> Option<usize> {
    let kept = start + paragraph.orphans;
    if fitting < kept {
        return None;
    }
    let cut = paragraph.widows_cut();
    // A continued piece begins at the top of its column, so the lines the
    // widows ask for fit it when they fit the column's height.
    if start > 0 && (cut <= start || !lines_fit_column(paragraph, cut, height)) {
        return Some(fitting);
    }
    Some(fitting.min(cut.max(kept)))
}

/// Whether the lines of `paragraph` from `first` on, with the edge below the
/// last, fit a column of `height` together.
fn lines_fit_column(paragraph: &Paragraph, first: usize, height: f32) -> bool {
    paragraph.extents.get(first).is_some_and(|&(top, _)| {
        paragraph.extents[paragraph.extents.len() - 1].1 - top + paragraph.edge_end
            <= height + f32::EPSILON
    })
}

/// The block-start and block-end border and padding of `child`, laid out as
/// `layout`, that a column end does not cut when it slices the box, `sliced`,
/// and paints its pieces as [`lineless::slices_decorations`] says: none for
/// a box that is not sliced, or whose pieces repeat or do not paint them.
fn own_slice_edges(
    tree: &LayoutSession<'_>,
    child: usize,
    sliced: bool,
    layout: &BoxLayout,
) -> (f32, f32) {
    if sliced && lineless::slices_decorations(tree, child) {
        block_edges(layout)
    } else {
        (0.0, 0.0)
    }
}

fn finish_group(mut placements: Vec<Option<Placement>>, used: f32) -> Group {
    for placement in placements.iter_mut().flatten() {
        if placement.fragments.len() > 1 {
            let to_column_end = (used - placement.first_y).max(0.0);
            // The first piece of a sliced box ends above the column end when
            // its block-end border and padding went on alone.
            placement.first_height = if placement.sliced {
                placement.first_height.min(to_column_end)
            } else {
                to_column_end
            };
        }
    }
    Group {
        placements,
        height: used,
        flow: None,
    }
}

/// One line range of a nested container's paragraph in a row of its
/// columns. Row `n` lies in the `n`th outer column the container reaches.
pub(super) struct RowFragment {
    /// Index of the paragraph's entry.
    pub(super) entry: usize,
    pub(super) line_start: usize,
    pub(super) line_end: usize,
    pub(super) row: usize,
    /// Column of the nested container within the row.
    pub(super) column: usize,
    /// Block offset of the fragment's border box from the row's top.
    pub(super) y: f32,
    pub(super) height: f32,
}

pub(super) struct Rows {
    pub(super) fragments: Vec<RowFragment>,
    /// Used block size of each row, from the first.
    pub(super) heights: Vec<f32>,
}

/// Why [`fill_rows`] made no rows.
#[derive(Debug, PartialEq)]
pub(super) enum RowsStop {
    /// The entries are not plain paragraphs or do not fit.
    Unsupported,
    /// The records of the rows outgrow the fragment budget.
    Exhausted,
}

/// Fill the paragraphs of a nested column container into rows of its
/// columns: the first row holds `first` of block size, every later row
/// `later`. The last row is balanced unless the container fills its columns
/// sequentially, and every row with `column-fill: balance-all`. Fails when the
/// entries are not plain paragraphs or do not fit.
///
/// Rows after the first need a box record each, and every fragment needs one;
/// `budget` is the number of records left. Planning stops as soon as the rows
/// outgrow it, so the work and memory of a plan stay within the budget and one
/// row, however many lines follow. This reports exhaustion whether or not the
/// rows past that point could have been placed, as telling the two apart
/// would take the planning the budget is there to stop.
pub(super) fn fill_rows(
    tree: &LayoutSession<'_>,
    entries: &[Measurement],
    context: FragmentationContext,
    first: f32,
    later: f32,
    budget: usize,
) -> Result<Rows, RowsStop> {
    let Collected {
        paragraphs,
        paragraph_count: count,
        high: ceiling,
        ..
    } = collect(
        tree,
        &Flow::plain(entries),
        false,
        BlockEdges::Refused,
        SizedBoxes::None,
        None,
        false,
    )
    .ok_or(RowsStop::Unsupported)?;
    if count == 0 || context.column_count == 0 {
        return Err(RowsStop::Unsupported);
    }
    let mut result = Rows {
        fragments: Vec::new(),
        heights: Vec::new(),
    };
    let mut resume = FlowCursor::default();
    loop {
        let row = result.heights.len();
        let capacity = if row == 0 { first } else { later };
        if !capacity.is_finite() || capacity <= 0.0 {
            return Err(RowsStop::Unsupported);
        }
        let mut chunk = fill_chunk(&paragraphs, context, capacity, resume, true)
            .ok_or(RowsStop::Unsupported)?;
        // `balance` balances the last row only, `balance-all` every row; a
        // balanced row keeps the content the full row would hold.
        let balance = context.column_fill == ColumnFillValue::BalanceAll
            || (context.column_fill != ColumnFillValue::Auto && chunk.next.is_none());
        let mut divided = 0.0;
        if balance {
            let next = chunk.next;
            let mut low = avoided_height(&paragraphs, resume, next).min(capacity);
            let mut high = capacity;
            for _ in 0..32 {
                if high - low <= 0.001 {
                    break;
                }
                let trial = (low + high) * 0.5;
                if let Some(candidate) = fill_chunk(&paragraphs, context, trial, resume, false)
                    && candidate.next == next
                {
                    high = trial;
                    chunk = candidate;
                } else {
                    low = trial;
                }
            }
            // The last row is as tall as what remains in one column divided
            // among the columns, if that is more than the least height that
            // holds it; the margin below its last paragraph is part of what is
            // divided, and does not have to fit.
            if next.is_none() {
                divided = divided_height(&paragraphs, context, resume, ceiling)
                    .unwrap_or(0.0)
                    .min(capacity);
                if divided > chunk.group.height
                    && let Some(candidate) =
                        fill_chunk(&paragraphs, context, divided, resume, false)
                    && candidate.next.is_none()
                {
                    chunk = candidate;
                }
            }
        }
        let height = if chunk.next.is_some() && !balance {
            capacity
        } else {
            chunk.group.height.max(divided)
        };
        for (offset, placement) in chunk.group.placements.into_iter().enumerate() {
            let entry = resume.paragraph + offset;
            let (Some(placement), Some(paragraph)) = (placement, &paragraphs[entry]) else {
                continue;
            };
            for range in placement.fragments {
                let y = placement.first_y + range.y;
                let natural =
                    paragraph.extents[range.line_end - 1].1 - paragraph.extents[range.line_start].0;
                result.fragments.push(RowFragment {
                    entry,
                    line_start: range.line_start,
                    line_end: range.line_end,
                    row,
                    column: range.fragmentainer,
                    y,
                    height: if range.line_end < paragraph.extents.len() {
                        (height - y).max(0.0)
                    } else {
                        natural
                    },
                });
            }
        }
        result.heights.push(height);
        // One row needs no records, as the container keeps its own. Longer
        // plans need a box record for each row after the first and one for
        // each fragment, and at least one more fragment for every row still
        // to come.
        let still_to_come = usize::from(chunk.next.is_some());
        let rows = result.heights.len() + still_to_come;
        if rows > 1 && rows - 1 + result.fragments.len() + still_to_come > budget {
            return Err(RowsStop::Exhausted);
        }
        let Some(next) = chunk.next else {
            return Ok(result);
        };
        // A continuation only follows an advanced line or paragraph.
        debug_assert!(next != resume);
        resume = next;
    }
}

/// The existing finite allowance beyond the outer block edges of a
/// paragraph. The inline axis is represented separately and has no limit.
pub(super) const BLOCK_INK_REACH: f32 = 1.0e5;

/// The column's block cut with an unbounded inline axis. With `open`, the
/// cut leaves the box open above the column, for the first piece of a box,
/// and below it, for the last: only the breaks cut such a box.
pub(super) fn column_window(
    rect: crate::fragment::FragmentRect,
    context: FragmentationContext,
    height: f32,
    (open_above, open_below): (bool, bool),
) -> raikiri_traits::PaintClip {
    let above = if open_above { BLOCK_INK_REACH } else { 0.0 };
    let below = if open_below { BLOCK_INK_REACH } else { 0.0 };
    inline_open_clip(crate::fragment::FragmentRect {
        x: rect.x,
        y: context.origin_y - above,
        width: rect.width,
        height: height + above + below,
    })
}

pub(super) fn inline_open_clip(rect: crate::fragment::FragmentRect) -> raikiri_traits::PaintClip {
    let mut clip: raikiri_traits::PaintClip = rect.into();
    clip.clip_x = false;
    clip
}

/// [`inline_open_clip`] that cuts only the box's own background, borders
/// and outline, and lets the ink of what it holds show past it.
pub(super) fn decoration_clip(rect: crate::fragment::FragmentRect) -> raikiri_traits::PaintClip {
    let mut clip = inline_open_clip(rect);
    clip.clips_content = false;
    clip
}

pub(super) struct PagedFragment {
    pub(super) child: usize,
    /// The index of the child's entry in the flow.
    entry: usize,
    /// The wrapper that holds the child, if one does.
    pub(super) wrapper: Option<usize>,
    pub(super) line_start: usize,
    pub(super) line_end: usize,
    pub(super) fragmentainer: usize,
    pub(super) rect: crate::fragment::FragmentRect,
    /// Where what the fragment shows of its box ends: the bottom of `rect`,
    /// unless the fragment is a piece of a sliced box that paints whole and
    /// that its column clips.
    bottom: f32,
    /// Whether the fragment holds lines of its box, rather than a piece of a
    /// box with no lines.
    pub(super) holds_lines: bool,
    /// The cut of the column, or `None` for a fragment that holds its whole
    /// paragraph, which has no neighbour to keep out.
    pub(super) clip: Option<raikiri_traits::PaintClip>,
}

/// A wrapper whose boxes joined the flow of a container filled page by page,
/// by its border box from the top of its first piece to the bottom of its
/// lowest, in the container's space.
pub(super) struct PagedWrapper {
    pub(super) node: usize,
    /// The wrapper that holds it, if one does.
    pub(super) wrapper: Option<usize>,
    pub(super) rect: crate::fragment::FragmentRect,
    /// For a wrapper that paints (see [`paints_pieces`]) and reaches more
    /// than one column, a piece in each column it reaches, in order. The
    /// first holds its boxes, placed from `rect`; the others paint its
    /// background and borders there. Empty for a wrapper that keeps one
    /// record.
    pub(super) pieces: Vec<WrapperPiece>,
}

/// A piece of a wrapper that paints, in one column of a page.
pub(super) struct WrapperPiece {
    pub(super) fragmentainer: usize,
    pub(super) rect: crate::fragment::FragmentRect,
    pub(super) clip: raikiri_traits::PaintClip,
}

pub(super) struct PagedGroup {
    /// The wrappers, each before the boxes and wrappers it holds.
    pub(super) wrappers: Vec<PagedWrapper>,
    pub(super) fragments: Vec<PagedFragment>,
    pub(super) groups: Vec<crate::fragment::MulticolGroup>,
    pub(super) end: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paginate(
    tree: &LayoutSession<'_>,
    entries: &[Measurement],
    context: FragmentationContext,
    owner_y: f32,
    content_end: Option<f32>,
    break_before: Option<u32>,
    page_for: &impl Fn(f32) -> (u32, f32, f32),
    work: &mut ProjectionWork<'_, '_>,
) -> Result<Option<PagedGroup>, LayoutError> {
    let line_count = entries
        .iter()
        .map(|(child, ..)| {
            tree.nodes[*child]
                .ifc
                .as_ref()
                .and_then(|root| root.lines.as_ref())
                .map_or(0, |lines| lines.lines.len())
        })
        .sum::<usize>();
    work.charge(entries.len().saturating_add(line_count))?;
    // A wrapper that paints joins the flow too: it gets a piece in each
    // column of each page it reaches (see `paged_wrappers`).
    let flow = Flow::of(tree, entries, false).unwrap_or_else(|| Flow::plain(entries));
    // The lines of the paragraphs inside wrappers are charged here, as those
    // of the container's own are above.
    let wrapped_lines = flow
        .entries
        .iter()
        .zip(&flow.parents)
        .filter(|(_, parent)| parent.is_some())
        .map(|((child, ..), _)| {
            tree.nodes[*child]
                .ifc
                .as_ref()
                .and_then(|root| root.lines.as_ref())
                .map_or(0, |lines| lines.lines.len())
        })
        .sum::<usize>();
    work.charge(flow.entries.len().saturating_add(wrapped_lines))?;
    let entries = &flow.entries;
    // The page stream places lines, the padding and border above or below
    // the boxes of a wrapper, which it records as pieces of the wrapper, and
    // sized boxes with no lines, which a column end slices.
    let Some(Collected {
        paragraphs,
        paragraph_count: count,
        high: ceiling,
        room,
        ..
    }) = collect(
        tree,
        &flow,
        false,
        BlockEdges::Sliced,
        SizedBoxes::Leaves,
        None,
        true,
    )
    else {
        return Ok(None);
    };
    if count == 0 || context.column_count == 0 {
        return Ok(None);
    }
    let mut result = PagedGroup {
        wrappers: Vec::new(),
        fragments: Vec::new(),
        groups: Vec::new(),
        end: context.origin_y,
    };
    let mut resume = FlowCursor::default();
    let mut absolute_y = owner_y + context.origin_y;
    // The top and the height of the columns of each page, by page index.
    let mut pages = HashMap::<usize, (f32, f32)>::new();
    loop {
        let (page_index, page_origin, page_height) = page_for(absolute_y);
        if !work.page_available(page_index)? {
            break;
        }
        // The columns of a page start no higher than its origin, which is
        // below the end of the last page when the container repeats its
        // border and padding there.
        absolute_y = absolute_y.max(page_origin);
        // The columns of a container of a definite height end with its
        // content box; content past there overflows them, which the pages do
        // not fill again.
        let page_end = content_end.map_or(page_origin + page_height, |end| {
            (page_origin + page_height).min(owner_y + end)
        });
        let capacity = page_end - absolute_y;
        if !capacity.is_finite() || capacity <= 0.0 {
            return Ok(None);
        }
        // A fill visits the paragraphs from `resume` until the page's columns
        // are full; charge what it visited. Placing lines is logarithmic in
        // a paragraph's lines, and each placed range is charged below.
        // Content before the columns on their first page, the page
        // `break_before` names, leaves a break before them.
        let follows_content = break_before == Some(page_index)
            && resume == FlowCursor::default()
            && absolute_y > page_origin + 0.001;
        let filled = fill_chunk_with(
            &paragraphs,
            context,
            capacity,
            resume,
            false,
            false,
            follows_content,
            false,
        );
        work.charge(visited(&paragraphs, resume, filled.as_ref()))?;
        let Some(mut chunk) = filled else {
            // A short remainder can contain fewer lines than the paragraph's
            // break minima. Retry at the next complete page, without a soft
            // break inside the paragraph or a zero-progress page loop.
            if absolute_y > page_origin + 0.001 {
                absolute_y = page_origin + page_height;
                continue;
            }
            return Ok(None);
        };
        let mut divided = 0.0;
        // The columns are as tall as the lines a break keeps together where
        // those set their height, even when the lines that fit them end
        // higher.
        let mut kept = 0.0f32;
        if chunk.next.is_none() && context.column_fill != ColumnFillValue::Auto {
            // Balanced columns grow rather than break between the padding
            // of a wrapper and the box next to it (see `fill_chunk_with`),
            // unless no height lets them: then they break there.
            let mut strict = room;
            for trial_strict in [room, false].into_iter().take(usize::from(room) + 1) {
                strict = trial_strict;
                let balance_fill = |height: f32| {
                    fill_chunk_with(
                        &paragraphs,
                        context,
                        height,
                        resume,
                        false,
                        strict,
                        false,
                        true,
                    )
                };
                let mut balanced = false;
                let mut low = avoided_height(&paragraphs, resume, None).min(capacity);
                let mut high = capacity;
                // When the lines a break keeps together already fit, the
                // columns are that tall; otherwise the search starts from the
                // avoided paragraphs.
                let floor = break_height(&paragraphs, resume).min(capacity);
                if floor > low {
                    let filled = balance_fill(floor);
                    work.charge(visited(&paragraphs, resume, filled.as_ref()))?;
                    if let Some(candidate) = filled
                        && candidate.next.is_none()
                    {
                        high = floor;
                        low = floor;
                        kept = floor;
                        chunk = candidate;
                        balanced = true;
                    }
                }
                for _ in 0..32 {
                    if high - low <= 0.001 {
                        break;
                    }
                    let trial = (low + high) * 0.5;
                    let filled = balance_fill(trial);
                    work.charge(visited(&paragraphs, resume, filled.as_ref()))?;
                    if let Some(candidate) = filled
                        && candidate.next.is_none()
                    {
                        high = trial;
                        chunk = candidate;
                        balanced = true;
                    } else {
                        low = trial;
                    }
                }
                if balanced {
                    break;
                }
            }
            // The last page's columns are as tall as what remains in one
            // column divided among them, if that is more than the least
            // height that holds it.
            work.charge(paragraphs.len().saturating_sub(resume.paragraph) + 1)?;
            divided = divided_height(&paragraphs, context, resume, ceiling)
                .unwrap_or(0.0)
                .min(capacity);
            if divided > chunk.group.height {
                let filled = fill_chunk_with(
                    &paragraphs,
                    context,
                    divided,
                    resume,
                    false,
                    strict,
                    false,
                    false,
                );
                work.charge(visited(&paragraphs, resume, filled.as_ref()))?;
                if let Some(candidate) = filled
                    && candidate.next.is_none()
                {
                    chunk = candidate;
                }
            }
        }
        // Columns that fill in turn reach the end of the page once their
        // content goes on past the first of them there, as the columns broke
        // (CSS Multi-column 1, 8.2).
        let broke = context.column_fill == ColumnFillValue::Auto
            && chunk.group.placements.iter().flatten().any(|placement| {
                placement
                    .fragments
                    .iter()
                    .any(|range| range.fragmentainer > 0)
            });
        let height = if chunk.next.is_some() || broke {
            capacity
        } else {
            chunk.group.height.max(divided).max(kept)
        };
        let group_y = absolute_y - owner_y;
        let planned = chunk.group.height;
        let mut occupied = std::collections::BTreeSet::new();
        for (offset, placement) in chunk.group.placements.into_iter().enumerate() {
            let index = resume.paragraph + offset;
            let Some(placement) = placement else {
                continue;
            };
            let Some(paragraph) = &paragraphs[index] else {
                continue; // cov:ignore: fill_chunk only creates placements for present paragraphs.
            };
            // The padding and border of a wrapper that a column end cuts
            // is left to the other strategies: its pieces here would each
            // hold all of it.
            let extent = paragraph.extents.first().zip(paragraph.extents.last());
            let whole = paragraph.edge_start
                + extent.map_or(0.0, |(first, last)| last.1 - first.0)
                + paragraph.edge_end;
            if flow.roles[index] != Role::Box
                && placement.fragments.iter().any(|range| {
                    range.y < -f32::EPSILON
                        || placement.first_y + range.y + whole > height + f32::EPSILON
                })
            {
                return Ok(None);
            }
            if paragraph.sized_leaf {
                let leaf = LeafPlacement {
                    flow: &flow,
                    index,
                    placement: &placement,
                    total: paragraph.extents[0].1 - paragraph.extents[0].0,
                    taken: if index == resume.paragraph {
                        resume.offset
                    } else {
                        0.0
                    },
                    continues: chunk.next.is_some_and(|next| next.paragraph == index),
                };
                let at = (page_index as usize, group_y, height, planned);
                let out = (&mut result.fragments, &mut occupied);
                push_leaf_pieces(tree, out, leaf, context, at, work)?;
                continue;
            }
            let mut ranges = placement.fragments.into_iter().peekable();
            while let Some(range) = ranges.next() {
                work.charge(1)?;
                let y = placement.first_y + range.y;
                // The piece before one that holds the edge below the last
                // line alone ends with that line, as the column breaks
                // between them: its clip hides the edge there.
                let edge_follows = ranges
                    .peek()
                    .is_some_and(|next| next.line_start >= next.line_end);
                let goes_on = range.line_end < paragraph.extents.len() || edge_follows;
                // A piece that the paragraph goes on from runs to the end of
                // its column. With sliced edges its box goes on past there by
                // the edge below the last line, and a piece after the first
                // begins above its column by the edge above the first line
                // (`range.y`), so the column hides both where the paragraph
                // breaks. The last piece ends with the edge below the lines;
                // a piece that holds that edge alone holds no line.
                let box_height = if range.line_end < paragraph.extents.len() {
                    (height - y).max(0.0)
                        + if paragraph.cloned {
                            0.0
                        } else {
                            paragraph.edge_end
                        }
                } else {
                    let lines = if range.line_start < range.line_end {
                        paragraph.extents[range.line_end - 1].1
                            - paragraph.extents[range.line_start].0
                    } else {
                        0.0
                    };
                    paragraph.edge_start + lines + paragraph.edge_end
                };
                let column = range.fragmentainer;
                let fragmentainer = (page_index as usize)
                    .checked_mul(context.column_count)
                    .and_then(|first| first.checked_add(column))
                    .ok_or(LayoutError::FragmentLimitExceeded {
                        limit: tree.fragment_tree.limit,
                    })?;
                let x = context.origin_x + context.column_offset_x(column);
                occupied.insert(column);
                let rect = crate::fragment::FragmentRect {
                    x: x + flow.insets[index] + entries[index].2.margin.left,
                    y: group_y + y,
                    width: entries[index].2.size.width,
                    height: box_height,
                };
                result.fragments.push(PagedFragment {
                    child: entries[index].0,
                    entry: index,
                    wrapper: flow.parents[index].map(|open| entries[open].0),
                    line_start: range.line_start,
                    line_end: range.line_end,
                    fragmentainer,
                    rect,
                    bottom: rect.y + rect.height,
                    holds_lines: true,
                    // The clip cuts a fragment at the block edges of its
                    // column, so the lines of its neighbours stay out, and
                    // leaves the inline axis open. The edge where the
                    // paragraph begins or ends has no neighbour behind it,
                    // so what the box paints there, an outline for one,
                    // stays visible too.
                    clip: (range.line_start > 0 || goes_on).then(|| {
                        let top = if range.line_start == 0 {
                            group_y - BLOCK_INK_REACH
                        } else {
                            group_y
                        };
                        let bottom = if edge_follows {
                            group_y + y + box_height - paragraph.edge_end
                        } else if !goes_on {
                            group_y + height + BLOCK_INK_REACH
                        } else {
                            group_y + height
                        };
                        inline_open_clip(crate::fragment::FragmentRect {
                            x,
                            y: top,
                            width: context.column_width,
                            height: bottom - top,
                        })
                    }),
                });
            }
        }
        pages.insert(page_index as usize, (group_y, height));
        result.groups.push(crate::fragment::MulticolGroup {
            context: FragmentationContext {
                origin_y: group_y,
                available_height: Some(height),
                ..context
            },
            height,
            slice: None,
            occupied,
            run_start: None,
            min_height: 0.0,
        });
        result.end = group_y + height;
        let Some(next) = chunk.next else {
            break;
        };
        // A continuation advances a line, a paragraph or the offset into a
        // sized box, so it never stands where the page began.
        if next == resume {
            return Ok(None); // cov:ignore: fill_chunk returns a continuation only after advancing a line or a paragraph.
        }
        resume = next;
        absolute_y = page_origin + page_height;
    }
    let (wrappers, visited) = paged_wrappers(tree, &flow, &result.fragments, context, &pages);
    result.wrappers = wrappers;
    work.charge(result.wrappers.len().saturating_add(visited))?;
    Ok(Some(result))
}

/// Where the page stream placed a sized box with no lines: the `index`th
/// entry of `flow`, of block size `total`, of which the pages before took
/// `taken`. The box `continues` on the next page when this one ends it.
struct LeafPlacement<'a> {
    flow: &'a Flow,
    index: usize,
    placement: &'a Placement,
    total: f32,
    taken: f32,
    continues: bool,
}

/// Push the pieces of a sized box with no lines that the page stream placed
/// on page `page` of the columns, whose group starts at `group_y` and is
/// `height` tall, of the columns `planned` tall that the fill placed it in.
/// Each piece but the last fills the rest of its column, and the last holds
/// what is left of the box, unless the box goes on at the next page. The box paints whole in each piece, moved up by
/// what the earlier pieces took, and the column clips it, which slices its
/// block-axis border and padding (CSS Fragmentation 3, 5.4).
fn push_leaf_pieces(
    tree: &LayoutSession<'_>,
    (fragments, occupied): (
        &mut Vec<PagedFragment>,
        &mut std::collections::BTreeSet<usize>,
    ),
    leaf: LeafPlacement<'_>,
    context: FragmentationContext,
    (page, group_y, height, planned): (usize, f32, f32, f32),
    work: &mut ProjectionWork<'_, '_>,
) -> Result<(), LayoutError> {
    let LeafPlacement {
        flow,
        index,
        placement,
        total,
        taken: resumed,
        continues,
    } = leaf;
    let (child, _, layout, ..) = flow.entries[index];
    let count = placement.fragments.len();
    let mut taken = resumed;
    for (piece, range) in placement.fragments.iter().enumerate() {
        work.charge(1)?;
        let y = placement.first_y + range.y;
        // The last piece of the box, which is not the last on this page when
        // the box goes on at the next one.
        let last = piece + 1 == count && !continues;
        // The first piece of the box, which an earlier page may hold.
        let first = piece == 0 && resumed <= 0.0;
        // A piece between the first and the last fills the column the fill
        // planned, which may be shorter than the columns of the page.
        let used = if last {
            (total - taken).max(0.0)
        } else if piece == 0 {
            placement.first_height
        } else {
            (planned - y).max(0.0)
        };
        let column = range.fragmentainer;
        let fragmentainer = page
            .checked_mul(context.column_count)
            .and_then(|first| first.checked_add(column))
            .ok_or(LayoutError::FragmentLimitExceeded {
                limit: tree.fragment_tree.limit,
            })?;
        let x = context.origin_x + context.column_offset_x(column);
        occupied.insert(column);
        let rect = crate::fragment::FragmentRect {
            x: x + flow.insets[index] + layout.margin.left,
            y: group_y + y,
            width: layout.size.width,
            height: used,
        };
        fragments.push(PagedFragment {
            child,
            entry: index,
            wrapper: flow.parents[index].map(|open| flow.entries[open].0),
            line_start: range.line_start,
            line_end: range.line_end,
            fragmentainer,
            rect: lineless::sliced_rect(rect, Some((taken, total))),
            bottom: rect.y + rect.height,
            holds_lines: false,
            // The clip cuts a piece where the box breaks, and leaves the edges
            // where it begins and ends open, as a paragraph's are.
            clip: (count > 1 || continues || resumed > 0.0).then(|| {
                let top = if first {
                    group_y - BLOCK_INK_REACH
                } else {
                    group_y
                };
                // A piece before the last ends where the fill ended it, which
                // is above the end of its column when the edge below the box
                // goes on alone to the next one.
                let bottom = if last {
                    group_y + height + BLOCK_INK_REACH
                } else {
                    group_y + y + used
                };
                inline_open_clip(crate::fragment::FragmentRect {
                    x,
                    y: top,
                    width: context.column_width,
                    height: bottom - top,
                })
            }),
        });
        taken += used;
    }
    Ok(())
}

/// The border boxes of the wrappers of `flow`, from the pieces of the boxes
/// they hold, which are in flow order. A wrapper whose boxes have no piece
/// has none. `pages` gives the top and the height of the columns of each
/// page, by page index. Also gives how many pieces of boxes it went
/// through to place the pieces of wrappers.
fn paged_wrappers(
    tree: &LayoutSession<'_>,
    flow: &Flow,
    fragments: &[PagedFragment],
    context: FragmentationContext,
    pages: &HashMap<usize, (f32, f32)>,
) -> (Vec<PagedWrapper>, usize) {
    // The wrappers with pieces, which those inside them need too: each of
    // their pieces is placed in the piece of its column.
    let mut pieced = HashSet::new();
    let mut wrappers = Vec::new();
    let mut visited = 0usize;
    // Each wrapper with the range of the pieces of what it holds, when it
    // holds any.
    let held = flow.roles.iter().enumerate().filter_map(|(open, role)| {
        let Role::Open(close) = *role else {
            return None;
        };
        let start = fragments.partition_point(|fragment| fragment.entry < open);
        let end = fragments.partition_point(|fragment| fragment.entry <= close);
        Some((open, start, end, fragments[start..end].first()?))
    });
    for (open, start, end, first) in held {
        let (layout, first_layout) = (flow.entries[open].2, flow.entries[first.entry].2);
        let bottom = fragments[start..end]
            .iter()
            .map(|fragment| fragment.bottom)
            .fold(first.rect.y, f32::max);
        // The pieces start at the left of a column, past the insets of their
        // wrappers.
        let x = first.rect.x - flow.insets[first.entry] - first_layout.margin.left
            + flow.insets[open]
            + layout.margin.left;
        let rect = crate::fragment::FragmentRect {
            x,
            y: first.rect.y,
            width: layout.size.width,
            height: bottom - first.rect.y,
        };
        let node = flow.entries[open].0;
        let wrapper = flow.parents[open].map(|parent| flow.entries[parent].0);
        let inside_pieces = wrapper.is_some_and(|outer| pieced.contains(&outer));
        let pieces = if inside_pieces || paints_pieces(tree, node) {
            visited = visited.saturating_add(end - start);
            wrapper_pieces(
                tree,
                node,
                rect,
                &fragments[start..end],
                first.fragmentainer,
                context,
                pages,
                inside_pieces,
            )
        } else {
            Vec::new()
        };
        if !pieces.is_empty() {
            pieced.insert(node);
        }
        wrappers.push(PagedWrapper {
            node,
            wrapper,
            rect,
            pieces,
        });
    }
    (wrappers, visited)
}

/// The pieces of `node`, a wrapper that paints, whose border box `rect`
/// starts in fragmentainer `first`, from the pieces `fragments` of what it
/// holds and its own edges: one in each column they reach, from the top of
/// the wrapper or of the column to the end of the column or of what the
/// wrapper holds there. A wrapper that slices its block-axis border and
/// padding paints whole in each piece, moved up by what the earlier pieces
/// took, and the column clips it. Empty when it reaches one column, unless
/// `always`, for a wrapper inside one with pieces.
#[allow(clippy::too_many_arguments)]
fn wrapper_pieces(
    tree: &LayoutSession<'_>,
    node: usize,
    rect: crate::fragment::FragmentRect,
    fragments: &[PagedFragment],
    first: usize,
    context: FragmentationContext,
    pages: &HashMap<usize, (f32, f32)>,
    always: bool,
) -> Vec<WrapperPiece> {
    let mut columns: Vec<(usize, f32)> = Vec::new();
    for fragment in fragments {
        let bottom = fragment.bottom;
        match columns.last_mut() {
            Some((fragmentainer, end)) if *fragmentainer == fragment.fragmentainer => {
                *end = end.max(bottom);
            }
            _ => columns.push((fragment.fragmentainer, bottom)),
        }
    }
    if (columns.len() < 2 && !always) || context.column_count == 0 {
        return Vec::new();
    }
    let count = columns.len();
    let geometry = |fragmentainer: usize| pages.get(&(fragmentainer / context.column_count));
    // A piece before the last runs to the end of its column: the page
    // stream moves the last lines of a box with the padding and border
    // below it, so a column end inside the wrapper cuts what it holds.
    let heights: Vec<f32> = columns
        .iter()
        .enumerate()
        .map(|(index, &(fragmentainer, end))| {
            let (column_top, column_height) = geometry(fragmentainer).copied().unwrap_or_default();
            let top = if index == 0 { rect.y } else { column_top };
            let bottom = if index + 1 == count {
                end
            } else {
                column_top + column_height
            };
            (bottom - top).max(0.0)
        })
        .collect();
    let total: f32 = heights.iter().sum();
    let sliced = lineless::slices_decorations(tree, node);
    let first_column = first % context.column_count;
    let mut taken = 0.0f32;
    let mut pieces = Vec::with_capacity(count);
    for (index, (&(fragmentainer, _), height)) in columns.iter().zip(heights).enumerate() {
        let (column_top, column_height) = geometry(fragmentainer).copied().unwrap_or_default();
        let column = fragmentainer % context.column_count;
        let top = if index == 0 { rect.y } else { column_top };
        let piece = crate::fragment::FragmentRect {
            x: rect.x + context.column_offset_x(column) - context.column_offset_x(first_column),
            y: top,
            height,
            ..rect
        };
        // The clip cuts the piece where the wrapper breaks, and leaves the
        // edges where it begins and ends open, as a paragraph's are, so the
        // ink of what it holds may overflow there.
        let clip_top = if index == 0 {
            column_top - BLOCK_INK_REACH
        } else {
            column_top
        };
        let clip_bottom = if index + 1 == count {
            column_top + column_height + BLOCK_INK_REACH
        } else {
            column_top + column_height
        };
        pieces.push(WrapperPiece {
            fragmentainer,
            rect: lineless::sliced_rect(piece, sliced.then_some((taken, total))),
            clip: inline_open_clip(crate::fragment::FragmentRect {
                y: clip_top,
                height: clip_bottom - clip_top,
                ..piece
            }),
        });
        taken += height;
    }
    pieces
}

/// Paragraphs a fill from `resume` visited. A failed fill stops anywhere up
/// to the end of the group, so it is charged as if it visited the rest.
fn visited(paragraphs: &[Option<Paragraph>], resume: FlowCursor, chunk: Option<&Chunk>) -> usize {
    chunk.map_or(paragraphs.len().saturating_sub(resume.paragraph), |chunk| {
        chunk.group.placements.len()
    }) + 1
}

/// Whether `id` holds one row of lines and nothing else to break between:
/// one line at most in each box, at least one line in all, and the in-flow
/// boxes inside each box side by side, each holding one row in turn. A column
/// end then finds no place to break inside the box (CSS Fragmentation 3, 4.1),
/// so the box goes whole to a column, as browsers place it. A box with no
/// lines would instead be sliced at a column end. Boxes with no block size
/// take no room and are left aside. At most [`MAX_WHOLE_BOX_DESCENDANTS`]
/// boxes are looked at.
fn holds_one_row_of_lines(tree: &LayoutSession<'_>, id: usize) -> bool {
    let mut pending = vec![id];
    let mut seen = 0usize;
    let mut has_line = false;
    while let Some(id) = pending.pop() {
        seen += 1;
        if seen > super::MAX_WHOLE_BOX_DESCENDANTS {
            return false;
        }
        let node = layout_node(tree, id);
        let lines = node
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .map_or(0, |lines| lines.lines.len());
        if lines > 1 {
            return false;
        }
        has_line |= lines == 1;
        let mut lowest_top = f32::NEG_INFINITY;
        let mut highest_bottom = f32::INFINITY;
        // Text that a table, row group or row wraps in anonymous cells sits
        // in those cells.
        let anonymous_cells: Vec<usize> =
            tree.anonymous_table_cells(id).map(|(key, _)| key).collect();
        for child in flow_children(tree, id).into_iter().chain(anonymous_cells) {
            // Text that a flex or grid box wraps in an anonymous item holds
            // the lines of that item.
            let child_node = layout_node(tree, child);
            if !matches!(child_node.kind(), NodeKind::Element | NodeKind::Text)
                || !child_node.is_in_document()
                || child_node.is_display_none()
            {
                continue;
            }
            let layout = child_node.layout;
            if layout.size.height > 0.0 {
                lowest_top = lowest_top.max(layout.location.y);
                highest_bottom = highest_bottom.min(layout.location.y + layout.size.height);
            }
            pending.push(child);
        }
        if lowest_top >= highest_bottom {
            return false;
        }
    }
    has_line
}

#[cfg(test)]
mod tests;
