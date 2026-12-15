//! Block containers in vertical writing modes.
//!
//! Taffy's block algorithm stacks children down the physical y axis, which
//! is the block axis of `horizontal-tb` only. In `vertical-rl` and
//! `vertical-lr` the block axis is the physical x axis and the inline axis
//! is the physical y axis (CSS Writing Modes 4 §2.1): block-level boxes
//! stack from right to left in `vertical-rl` and from left to right in
//! `vertical-lr`, and each one fills the container's physical height.
//!
//! This module runs taffy's block algorithm on a transposed view of such a
//! container. While the container is laid out, taffy reads the container's
//! style and its children's styles with the physical axes swapped: a
//! physical height is a transposed width, and the block-start edge (the
//! right edge in `vertical-rl`, the left edge in `vertical-lr`) is the
//! transposed top. Each child is laid out on its own physical axes, with
//! the sizes taffy asks for swapped back, and its output is swapped again
//! for taffy. When taffy has placed the children, their layouts are mapped
//! back to physical coordinates, measured from the container's block-start
//! edge.
//!
//! Same-writing-mode block descendants keep sharing their parent's block
//! formatting context on these transposed axes. Orthogonal flows and boxes
//! that establish an independent formatting context still start their own.

use crate::layout::context::LayoutSession;
use std::collections::HashMap;

use crate::layout::protocol::{
    AvailableSpace, Baselines, LayoutInput, LayoutOutput, NodeId, RequestedAxis, RunMode,
    SizingMode,
};
use raikiri_layout_geometry::{Edges, Line, Size};
use raikiri_layout_style::values::{AlignItemsKeyword, ExpandedDimension, Position, ResolveOrZero};

use super::block_flow::compute_block_flow;
use super::transposed_axes::{
    OverflowFrame, padding_box, physical_layout, swap, transpose_child_output_to_vertical,
    transpose_inputs, transpose_output_to_physical,
};
use super::vertical_oof::used_writing_mode;
use crate::document::Document;
use crate::node::{FormattingContext, NodeFlags};
use raikiri_style::property::{DisplayValue, WritingMode};

/// A vertical block container being laid out on transposed axes.
#[derive(Clone, Debug)]
pub(crate) struct TransposedBlock {
    id: u64,
    container: usize,
    right_to_left: bool,
    /// The physical width of the container's content box, when definite.
    block_space: Option<f32>,
    /// Whether that width is the one the container's content gives it, so
    /// that it stays open for the percentage widths of its children.
    block_space_from_content: bool,
    children: Vec<usize>,
    container_view: Option<crate::layout::style_views::frozen::FrozenViewInput>,
    child_views: HashMap<usize, crate::layout::style_views::frozen::FrozenViewInput>,
    /// The children taffy stored a transposed layout for.
    placed: Vec<usize>,
    /// The writing mode whose axes the views of the frame are read on, when
    /// the container is a flex or grid container laid out on the axes of its
    /// own writing mode. A block container reads them with the physical axes
    /// swapped instead.
    own_axes: Option<WritingMode>,
}

impl TransposedBlock {
    /// A frame for `container` and its `children`, whose block axis runs
    /// from right to left when `right_to_left` is set. It holds no views
    /// until `prepare_frame_views` runs, which pushing the frame does.
    pub(super) fn new(
        tree: &mut LayoutSession<'_>,
        container: usize,
        children: Vec<usize>,
        right_to_left: bool,
    ) -> Self {
        Self {
            id: next_transposed_frame_id(tree),
            container,
            right_to_left,
            block_space: None,
            block_space_from_content: false,
            children,
            container_view: None,
            child_views: HashMap::default(),
            placed: Vec::new(),
            own_axes: None,
        }
    }

    /// A frame for the flex or grid container `container` and its `children`,
    /// whose views are read on the axes of the writing mode `writing_mode`
    /// of the container. The block axis runs from right to left in
    /// `vertical-rl` and `sideways-rl`.
    pub(super) fn on_own_axes(
        tree: &mut LayoutSession<'_>,
        container: usize,
        children: Vec<usize>,
        writing_mode: WritingMode,
    ) -> Self {
        let right_to_left = matches!(
            writing_mode,
            WritingMode::VerticalRl | WritingMode::SidewaysRl
        );
        Self {
            own_axes: Some(writing_mode),
            ..Self::new(tree, container, children, right_to_left)
        }
    }

    /// Whether the block axis of the container runs from right to left.
    pub(in crate::layout) fn right_to_left(&self) -> bool {
        self.right_to_left
    }

    /// Whether taffy runs the inline axis of the container from its far end:
    /// the direction of the container on its layout axes is `rtl`, which a
    /// reversed inline direction in a vertical writing mode produces too.
    /// `false` until the frame holds its views.
    pub(super) fn inline_reversed(&self) -> bool {
        self.container_view
            .as_ref()
            .is_some_and(|input| input.view().direction().is_rtl())
    }

    /// The borders of the container on its layout axes; zero until the frame
    /// holds its views.
    pub(super) fn container_border(&self) -> Edges<f32> {
        self.container_view.as_ref().map_or(Edges::ZERO, |input| {
            input.view().border().resolve_or_zero(None)
        })
    }

    /// Map overflow within a box's padding box on this frame's layout axes.
    fn overflow_frame(&self, padding_box: Size<f32>) -> OverflowFrame {
        OverflowFrame {
            block_reversed: self.right_to_left,
            inline_reversed: self.inline_reversed(),
            padding_box,
        }
    }

    /// Block flow interprets each child's overflow using that child's direction.
    fn child_overflow_frame(&self, child: usize, padding_box: Size<f32>) -> OverflowFrame {
        let input = self
            .child_views
            .get(&child)
            .expect("a frame holds its child's view input");
        OverflowFrame {
            inline_reversed: input.view().direction().is_rtl(),
            ..self.overflow_frame(padding_box)
        }
    }

    /// Whether the container is laid out on the axes of its own writing mode:
    /// a flex or grid container, as opposed to a block container.
    pub(super) fn is_on_own_axes(&self) -> bool {
        self.own_axes.is_some()
    }

    /// The container the frame was built for.
    pub(super) fn container(&self) -> usize {
        self.container
    }

    /// Resolve the percentages of the padding of the container against
    /// `basis`, the inline size of its containing block. The views of the
    /// frame must be prepared.
    pub(super) fn resolve_container_padding(&mut self, basis: Option<f32>) {
        if let Some(container) = &mut self.container_view {
            container.resolve_padding(basis);
        }
    }

    /// The children taffy stored a layout for on the axes of the frame, each
    /// once.
    pub(super) fn into_placed(mut self) -> Vec<usize> {
        self.take_placed()
    }

    /// Take the placed children while retaining the frame's prepared views.
    fn take_placed(&mut self) -> Vec<usize> {
        // Taffy may store a child's layout more than once; the last one stands.
        let mut placed = std::mem::take(&mut self.placed);
        placed.sort_unstable();
        placed.dedup();
        placed
    }

    pub(in crate::layout) fn has_child(&self, idx: usize) -> bool {
        self.child_views.contains_key(&idx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TransposedLocation {
    frame: usize,
    id: u64,
    child: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct TransposedStyleIndex(HashMap<usize, Vec<TransposedLocation>>);

impl TransposedStyleIndex {
    fn register(&mut self, block: &TransposedBlock, frame: usize) {
        self.0
            .entry(block.container)
            .or_default()
            .push(TransposedLocation {
                frame,
                id: block.id,
                child: None,
            });
        for &child in &block.children {
            self.0.entry(child).or_default().push(TransposedLocation {
                frame,
                id: block.id,
                child: Some(child),
            });
        }
    }

    fn remove(&mut self, idx: usize, location: TransposedLocation) {
        let locations = self.0.get_mut(&idx).expect("registered snapshot");
        assert_eq!(
            locations.pop(),
            Some(location),
            "snapshot registrations restore in reverse order"
        );
        if locations.is_empty() {
            self.0.remove(&idx);
        }
    }

    fn unregister(&mut self, block: &TransposedBlock, frame: usize) {
        for &child in &block.children {
            self.remove(
                child,
                TransposedLocation {
                    frame,
                    id: block.id,
                    child: Some(child),
                },
            );
        }
        self.remove(
            block.container,
            TransposedLocation {
                frame,
                id: block.id,
                child: None,
            },
        );
    }
}

pub(super) fn prepare_frame_views(tree: &mut LayoutSession<'_>, block: &mut TransposedBlock) {
    use crate::layout::style_views::frozen::FrozenViewInput;
    use raikiri_layout_style::{BridgeProjection, ClaimsPolicy, ViewContext};
    if block.container_view.is_some() {
        return;
    }
    let context = match block.own_axes {
        Some(layout_wm) => ViewContext {
            layout_wm,
            claims_policy: ClaimsPolicy::Positioning,
            ..ViewContext::default()
        },
        None => ViewContext {
            bridge_projection: BridgeProjection::BlockTranspose {
                right_to_left: block.right_to_left,
            },
            claims_policy: ClaimsPolicy::Positioning,
            ..ViewContext::default()
        },
    };
    block.container_view = Some(FrozenViewInput::capture(tree, block.container, context));
    for &child in &block.children {
        // The frame holds the container's axes, which are the ones the main
        // axis of a flex item with a zero automatic minimum is given in.
        let context = ViewContext {
            zero_min_main_axis: tree.zero_min_main_axis(child),
            ..context
        };
        let input = if tree.flex_main_axis_is_width(child).is_some() {
            FrozenViewInput::capture_flex_item(tree, child, context)
        } else {
            FrozenViewInput::capture(tree, child, context)
        };
        block.child_views.insert(child, input);
    }
}

fn push_transposed_frame(tree: &mut LayoutSession<'_>, mut block: TransposedBlock) {
    prepare_frame_views(tree, &mut block);
    tree.context
        .transposed_style_index
        .register(&block, tree.context.transposed_blocks.len());
    tree.context.transposed_blocks.push(block);
}

pub(crate) struct TransposedSizingUndo {
    frame: usize,
    id: u64,
    child: Option<usize>,
    view_previous: Option<raikiri_layout_style::OwnedOverrideUndo>,
}

impl TransposedSizingUndo {
    pub(crate) fn prepare(
        blocks: &[TransposedBlock],
        index: &TransposedStyleIndex,
        idx: usize,
    ) -> Vec<Self> {
        let mut undo = Vec::new();
        for location in index.0.get(&idx).into_iter().flatten() {
            if blocks
                .get(location.frame)
                .is_some_and(|block| block.id == location.id)
            {
                undo.push(Self {
                    frame: location.frame,
                    id: location.id,
                    child: location.child,
                    view_previous: None,
                });
            }
        }
        undo
    }

    fn view_target<'a>(
        &self,
        blocks: &'a mut [TransposedBlock],
    ) -> Option<&'a mut crate::layout::style_views::frozen::FrozenViewInput> {
        let block = &mut blocks[self.frame];
        assert_eq!(
            block.id, self.id,
            "scope restores the same transposed frame"
        );
        if let Some(child) = self.child {
            block.child_views.get_mut(&child)
        } else {
            block.container_view.as_mut()
        }
    }

    pub(crate) fn apply(
        &mut self,
        blocks: &mut [TransposedBlock],
        entry: &raikiri_layout_style::OwnedPropertyOverride,
    ) {
        let block = &blocks[self.frame];
        assert_eq!(
            block.id, self.id,
            "scope restores the same transposed frame"
        );
        self.view_previous = self
            .view_target(blocks)
            .map(|input| entry.replace_in(&mut input.late));
    }

    pub(crate) fn restore(mut self, blocks: &mut [TransposedBlock]) {
        if let Some(previous) = self.view_previous.take() {
            previous.restore(
                &mut self
                    .view_target(blocks)
                    .expect("frozen snapshot stays live")
                    .late,
            );
        }
    }
}

fn next_transposed_frame_id(tree: &mut LayoutSession<'_>) -> u64 {
    let id = tree.context.transposed_frame_serial;
    tree.context.transposed_frame_serial = id
        .checked_add(1)
        .expect("transposed frame serial exhausted");
    id
}

/// The block direction of `idx` when it lays out its block children on
/// vertical axes: `Some(true)` for `vertical-rl` and `sideways-rl`,
/// `Some(false)` for `vertical-lr` and `sideways-lr`.
///
/// A multicol container and the boxes in its flow run vertical writing on
/// horizontal axes, as their sizing properties do, and so do the boxes the
/// table algorithm lays out; they are left to the horizontal block path.
pub(crate) fn block_right_to_left(tree: &Document, idx: usize) -> Option<bool> {
    let right_to_left = match used_writing_mode(tree, idx) {
        WritingMode::VerticalRl | WritingMode::SidewaysRl => true,
        WritingMode::VerticalLr | WritingMode::SidewaysLr => false,
        _ => return None,
    };
    if is_table_box(tree.nodes[idx].display())
        && !tree.nodes[idx]
            .flags
            .contains(NodeFlags::FINAL_VERTICAL_TABLE_CELL)
    {
        return None;
    }
    // The style bridge records whether the box is in a multicol flow; the
    // root of an orthogonal flow in a horizontal multicol, and its contents,
    // are not (CSS Writing Modes 4 section 7.3).
    let multicol_flow = tree.nodes[idx].multicol_flow;
    (!multicol_flow).then_some(right_to_left)
}

/// Run the final physical layout of a vertical table cell on vertical axes.
/// Its cached measurement output uses horizontal axes, so neither pass may
/// reuse the other's cache entry even when its physical input sizes match.
pub(crate) fn with_final_vertical_table_cell<R>(
    tree: &mut LayoutSession<'_>,
    cell: usize,
    layout: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    debug_assert_eq!(tree.nodes[cell].display(), DisplayValue::TableCell);
    let was_final = tree.nodes[cell]
        .flags
        .contains(NodeFlags::FINAL_VERTICAL_TABLE_CELL);
    tree.nodes[cell]
        .flags
        .insert(NodeFlags::FINAL_VERTICAL_TABLE_CELL);
    tree.cache_clear_subtree(NodeId::from(cell));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| layout(tree)));
    tree.nodes[cell]
        .flags
        .set(NodeFlags::FINAL_VERTICAL_TABLE_CELL, was_final);
    tree.cache_clear_subtree(NodeId::from(cell));
    match result {
        Ok(output) => output,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

pub(crate) fn is_table_box(display: DisplayValue) -> bool {
    matches!(
        display,
        DisplayValue::Table
            | DisplayValue::InlineTable
            | DisplayValue::TableRowGroup
            | DisplayValue::TableHeaderGroup
            | DisplayValue::TableFooterGroup
            | DisplayValue::TableRow
            | DisplayValue::TableColumnGroup
            | DisplayValue::TableColumn
            | DisplayValue::TableCell
            | DisplayValue::TableCaption
    )
}

fn is_vertical(tree: &Document, idx: usize) -> bool {
    block_right_to_left(tree, idx).is_some()
}

impl LayoutSession<'_> {
    pub(crate) fn transposed_container_view(
        &self,
        idx: usize,
    ) -> Option<raikiri_layout_style::LayoutStyleView<'_>> {
        self.context
            .transposed_blocks
            .last()
            .filter(|block| block.container == idx)
            .map(|block| {
                block
                    .container_view
                    .as_ref()
                    .expect("prepared frame has a container input")
                    .view()
            })
    }
    pub(crate) fn transposed_child_view(
        &self,
        idx: usize,
    ) -> Option<raikiri_layout_style::LayoutStyleView<'_>> {
        self.context
            .transposed_blocks
            .last()
            .filter(|block| block.has_child(idx))
            .map(|block| {
                block
                    .child_views
                    .get(&idx)
                    .expect("prepared frame has a child input")
                    .view()
            })
    }

    /// Whether `idx` is a child of a block container that lays its children
    /// out on swapped axes and whose line-left side is its physical bottom, as
    /// in `sideways-lr` whatever its `direction` (CSS Writing Modes 4 section
    /// 3.1). The swapped axes put the physical top at the left, where a float
    /// on the line-left side of such a container would otherwise go.
    pub(crate) fn line_left_is_at_bottom(&self, idx: usize) -> bool {
        self.context.transposed_blocks.last().is_some_and(|block| {
            !block.is_on_own_axes()
                && block.has_child(idx)
                && used_writing_mode(self, block.container) == WritingMode::SidewaysLr
        })
    }

    /// Record that taffy stored a transposed layout for `idx`.
    pub(super) fn note_transposed_layout(&mut self, idx: usize) {
        if let Some(block) = self.context.transposed_blocks.last_mut()
            && block.has_child(idx)
        {
            block.placed.push(idx);
        }
    }
}

impl LayoutSession<'_> {
    /// Run `f` with the frame on top of the stack set aside, when that frame
    /// holds the child `idx`; `None` otherwise.
    ///
    /// The container's view is out of the stack meanwhile, so that the child
    /// and its own descendants see their physical styles. The frame returns
    /// to the stack when `f` unwinds too.
    pub(super) fn with_frame_set_aside<R>(
        &mut self,
        idx: usize,
        f: impl FnOnce(&mut Self, &TransposedBlock) -> R,
    ) -> Option<R> {
        self.context
            .transposed_blocks
            .last()
            .filter(|block| block.has_child(idx))?;
        let block = self.context.transposed_blocks.pop()?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, &block)));
        self.context.transposed_blocks.push(block);
        match result {
            Ok(result) => Some(result),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Lay out the child `node_id` of a vertical container, whose `inputs`
    /// are already on physical axes.
    ///
    /// Taffy resolves a box's percentage padding against the width of its
    /// parent, but the containing block of a child that lays out on
    /// horizontal axes is the vertical container, whose inline size is its
    /// physical height (CSS Writing Modes 4 §7.1). That inline size is the
    /// `padding_basis` such a child is given.
    pub(super) fn dispatch_physical_child(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        padding_basis: Option<f32>,
        block_ctx: Option<&mut super::block_flow::context::BlockContext<'_>>,
    ) -> LayoutOutput {
        if let Some(basis) = padding_basis {
            if super::column_cross_measure::item_cache_isolated(self, usize::from(node_id)) {
                return self.with_local_resolved_edges(usize::from(node_id), basis, |tree| {
                    tree.compute_child_layout_with_block_ctx(node_id, inputs, block_ctx)
                });
            }
            self.with_resolved_edges(usize::from(node_id), basis, false, |tree| {
                tree.compute_child_layout_with_block_ctx(node_id, inputs, block_ctx)
            })
        } else {
            self.compute_child_layout_with_block_ctx(node_id, inputs, block_ctx)
        }
    }

    /// Lay out `idx` on its physical axes when taffy asks for it as a child
    /// of the transposed container being laid out; `None` otherwise.
    pub(super) fn compute_transposed_child(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut super::block_flow::context::BlockContext<'_>>,
    ) -> Option<LayoutOutput> {
        let idx = usize::from(node_id);
        // An item of a flex or grid container shares no block formatting
        // context with it, and its sizes are not those of a block child.
        if self
            .context
            .transposed_blocks
            .last()
            .is_some_and(|block| block.has_child(idx) && block.is_on_own_axes())
        {
            let resolves_padding_on_physical_axes = resolves_padding_on_physical_axes(self, idx);
            return self.compute_adapted_child(node_id, inputs, resolves_padding_on_physical_axes);
        }
        self.with_frame_set_aside(idx, |tree, block| {
            let right_to_left = block_right_to_left(tree, block.container).unwrap_or(false);
            let share_context =
                block_ctx.is_some() && same_vertical_block_mode(tree, block.container, idx);
            let mut inputs = transpose_inputs(inputs, share_context);
            if block.block_space_from_content && takes_open_width_fallback(tree, idx) {
                // The block flow resolved the percentage against the width the
                // content gave the container; the child resolves it again
                // against the open width's fallback.
                inputs.parent_size.width = None;
                inputs.known_dimensions.width = None;
            }
            let inputs =
                orthogonal_child_inputs(tree, block.container, idx, inputs, block.block_space);
            // A vertical child transposes its own inputs and needs no help
            // with its percentage padding.
            let physical_padding_basis = resolves_padding_on_physical_axes(tree, idx)
                .then_some(inputs.parent_size.height)
                .flatten();
            let inputs =
                with_orthogonal_keyword_width(tree, node_id, inputs, physical_padding_basis);
            let child_block_ctx = if share_context { block_ctx } else { None };
            let output = tree.dispatch_physical_child(
                node_id,
                inputs,
                physical_padding_basis,
                child_block_ctx,
            );
            let reverse_extent = output.size.width;
            let border = tree.physical_style(idx).border().resolve_or_zero(None);
            let layout_border = Edges {
                left: border.top,
                right: border.bottom,
                top: border.left,
                bottom: border.right,
            };
            let physical = output.physical_overflow(
                padding_box(output.size, border).width,
                tree.physical_style(idx).direction().is_rtl(),
            );
            let overflow = block
                .child_overflow_frame(idx, padding_box(swap(output.size), layout_border))
                .on_layout_axes(physical);
            let mut output = transpose_child_output_to_vertical(
                output,
                right_to_left,
                reverse_extent,
                share_context,
            );
            output.scrollable_overflow_rect = overflow;
            output.overflow_origin = crate::layout::protocol::OverflowOrigin::ScrollOrigin;
            // A child's baselines are offsets from its own block-start edge,
            // which is this container's only when the block axes agree.
            if !same_vertical_block_mode(tree, block.container, idx) {
                output.baselines = Baselines::NONE;
            }
            output
        })
    }
}

/// Whether two boxes use the same transposed vertical block coordinate space.
fn same_vertical_block_mode(tree: &Document, parent: usize, child: usize) -> bool {
    !flows_horizontally(tree, parent)
        && !flows_horizontally(tree, child)
        && block_right_to_left(tree, parent).is_some_and(|parent_direction| {
            block_right_to_left(tree, child) == Some(parent_direction)
        })
}

/// Whether `idx` has a parent whose block context uses the same transposed
/// vertical coordinate space as `idx`.
pub(crate) fn has_same_vertical_block_parent(tree: &LayoutSession<'_>, idx: usize) -> bool {
    tree.taffy_parent_of(idx)
        .is_some_and(|parent| same_vertical_block_mode(tree, parent, idx))
}

/// Whether the child `idx` of a vertical container lays its own content out
/// on horizontal axes: a horizontal box.
fn flows_horizontally(tree: &Document, idx: usize) -> bool {
    !is_vertical(tree, idx)
}

/// Whether taffy resolves the percentage padding of the child `idx` of a
/// vertical container against the physical width of its parent: a child that
/// flows horizontally, or a box without children that is measured as a leaf
/// whatever its writing mode.
fn resolves_padding_on_physical_axes(tree: &Document, idx: usize) -> bool {
    let node = &tree.nodes[idx];
    flows_horizontally(tree, idx)
        || (node.children.is_empty()
            && !matches!(
                node.formatting_context,
                FormattingContext::Flex
                    | FormattingContext::Grid
                    | FormattingContext::Table
                    | FormattingContext::None
            ))
}

/// Whether the child `idx` of a vertical container has a padding that taffy
/// resolves against the physical width of its parent (see
/// [`resolves_padding_on_physical_axes`]) and that a percentage or a `calc()`
/// makes depend on that width. Only such a child needs the inline size of the
/// container as its basis: scoping the edges of any other empties the layout
/// cache of the box, and a chain of boxes that alternate between the two
/// writing directions then measures its content again for each probe.
pub(crate) fn pads_by_percentage_on_physical_axes(tree: &LayoutSession<'_>, idx: usize) -> bool {
    resolves_padding_on_physical_axes(tree, idx) && {
        let padding = tree.physical_style(idx).padding();
        [padding.left, padding.right, padding.top, padding.bottom]
            .into_iter()
            .any(super::edge_depends_on_basis)
    }
}

/// `inputs` for the child `idx` of a vertical container, already on
/// physical axes. A child that flows horizontally is an orthogonal flow:
/// its block size is its physical height, which comes from its content, not
/// from the inline size of the container that taffy stretched it to (CSS
/// Writing Modes 4 §7.3). Its inline size, the physical width, is the
/// fit-content width of its content in the physical width of the
/// container's content box, `block_space`, less its margins, when that is
/// definite (§7.3.1), so an auto width does not stretch to fill the
/// container. While that width is open, the percentages of the child's width
/// refer to the room [`open_width_room`] gives inside `container` instead.
///
/// [`open_width_room`]: crate::layout::ifc::boxes::open_width_room
fn orthogonal_child_inputs(
    tree: &LayoutSession<'_>,
    container: usize,
    idx: usize,
    inputs: LayoutInput,
    block_space: Option<f32>,
) -> LayoutInput {
    if !flows_horizontally(tree, idx)
        || inputs.sizing_mode != SizingMode::InherentSize
        || tree.nodes[idx].layout_position() == Position::Absolute
    {
        return inputs;
    }
    let style = tree.physical_style(idx);
    let mut inputs = inputs;
    if style.size().height.is_auto() {
        inputs.known_dimensions.height = None;
    }
    if let Some(space) = block_space {
        // The margin box has to fit, so the width left for fit-content is
        // what the margins leave. They resolve against the container's
        // inline size, its physical height.
        let margin = style
            .margin()
            .map(|margin| margin.resolve_or_zero(inputs.parent_size.height));
        inputs.available_space.width =
            AvailableSpace::Definite((space - margin.left - margin.right).max(0.0));
    }
    if inputs.parent_size.width.is_none() && has_percentage_width(tree, idx) {
        // The physical width of the container is indefinite, even once its
        // content sized it, so percentages of the child's width resolve
        // against the fallback the inline size of an orthogonal flow takes:
        // the width of the initial containing block within the container's
        // `max-width` (CSS Writing Modes 4 §7.3).
        inputs.parent_size.width = crate::layout::ifc::boxes::open_width_room(
            tree,
            crate::layout::ifc::boxes::max_width_cap(tree, container),
        );
    }
    inputs
}

/// Whether the `width`, `min-width` or `max-width` of `idx` has a percentage
/// in it.
fn has_percentage_width(tree: &LayoutSession<'_>, idx: usize) -> bool {
    let style = tree.physical_style(idx);
    [
        style.size().width,
        style.min_size().width.into(),
        style.max_size().width.into(),
    ]
    .into_iter()
    .any(|size: raikiri_layout_style::values::Dimension| size.uses_percentage())
}

/// `inputs` for the orthogonal flow `node_id` with the width its `fit-content`,
/// `min-content` or `max-content` keyword measures as the known width, as
/// [`with_orthogonal_fit_content`] gives it. An `auto` width stays with the
/// room `inputs` offer: a block container stretches to it, and a paragraph
/// shrinks to fit it. The probes resolve percentage padding against
/// `padding_basis` like the layout of the child does.
fn with_orthogonal_keyword_width(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    padding_basis: Option<f32>,
) -> LayoutInput {
    let idx = usize::from(node_id);
    if !flows_horizontally(tree, idx) || tree.physical_style(idx).size().width.is_auto() {
        return inputs;
    }
    with_orthogonal_fit_content(tree, node_id, inputs, |tree, probe| {
        tree.dispatch_physical_child(node_id, probe, padding_basis, None)
    })
}

/// Resolve the percentage paddings of the children of the transposed
/// container being laid out against the container's inline size, the inner
/// transposed width of its border box `width`. Taffy resolves an item's top
/// and bottom padding against the container's height, which is its
/// physical width here, while percentages of padding refer to the inline
/// size of the containing block on every side (CSS Writing Modes 4 §7.1).
pub(super) fn resolve_child_padding(tree: &mut LayoutSession<'_>, width: f32) -> f32 {
    let block = tree
        .context
        .transposed_blocks
        .last_mut()
        .expect("the container's block is pushed");
    let container = block
        .container_view
        .as_ref()
        .expect("a frame holds view input");
    let padding = container.view().padding().resolve_or_zero(None);
    let border = container.view().border().resolve_or_zero(None);
    let candidate_inline_size =
        (width - padding.left - padding.right - border.left - border.right).max(0.0);
    for input in block.child_views.values_mut() {
        input.resolve_padding(Some(candidate_inline_size));
    }
    candidate_inline_size
}

pub(super) fn with_transposed_frame<R>(
    tree: &mut LayoutSession<'_>,
    block: TransposedBlock,
    f: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> (R, TransposedBlock) {
    let id = block.id;
    push_transposed_frame(tree, block);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(tree)));
    let block = tree.context.transposed_blocks.pop().expect("pushed frame");
    tree.context
        .transposed_style_index
        .unregister(&block, tree.context.transposed_blocks.len());
    assert_eq!(block.id, id, "vertical frames restore in reverse order");
    match result {
        Ok(result) => (result, block),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// The inline size of the containing block of the vertical container `idx`,
/// which the percentages of its padding refer to (CSS Writing Modes 4 §7.1):
/// the physical height of a vertical parent, the physical width of a
/// horizontal one. `inputs` are on physical axes.
pub(super) fn containing_inline_size(
    tree: &LayoutSession<'_>,
    idx: usize,
    inputs: &LayoutInput,
) -> Option<f32> {
    // A flex item is measured without a main-axis parent size; the flex
    // container's definite size is recorded for its percentage edges.
    let flex_basis = super::flex_item_edge_basis(tree, idx).unwrap_or(Size::NONE);
    if tree
        .taffy_parent_of(idx)
        .is_some_and(|parent| is_vertical(tree, parent))
    {
        inputs.parent_size.height.or(flex_basis.height)
    } else {
        inputs.parent_size.width.or(flex_basis.width)
    }
}

/// Lay out the vertical block container `node_id`, whose block axis runs
/// from right to left when `right_to_left` is set, on transposed axes.
///
/// `inputs` are on physical axes, and so is the returned output.
pub(super) fn compute_vertical_block(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    right_to_left: bool,
    block_ctx: Option<&mut super::block_flow::context::BlockContext<'_>>,
) -> LayoutOutput {
    let idx = usize::from(node_id);
    let containing_inline_size = containing_inline_size(tree, idx, &inputs);
    let children: Vec<_> = tree.child_ids(node_id).map(usize::from).collect();
    let shares_parent_context = block_ctx.is_some();
    let mut inputs = transpose_inputs(inputs, shares_parent_context);
    let mut block = TransposedBlock::new(tree, idx, children, right_to_left);
    prepare_frame_views(tree, &mut block);
    block.resolve_container_padding(containing_inline_size);
    block.block_space = inputs.known_dimensions.height.map(|height| {
        let (padding, border) = {
            let view = block
                .container_view
                .as_ref()
                .expect("a frame holds view input")
                .view();
            (view.padding(), view.border())
        };
        let padding = padding.resolve_or_zero(None);
        let border = border.resolve_or_zero(None);
        (height - padding.top - padding.bottom - border.top - border.bottom).max(0.0)
    });
    let (output, mut block) = with_transposed_frame(tree, block, |tree| {
        if inputs.known_dimensions.width.is_none() && shrinks_to_fit(tree, idx, &inputs) {
            inputs.known_dimensions.width = Some(fit_content_inline_size(tree, node_id, inputs));
        }
        if let Some(width) = inputs.known_dimensions.width {
            resolve_child_padding(tree, width);
        }
        if block_size_follows_content(tree, node_id, inputs) {
            tree.context
                .transposed_blocks
                .last_mut()
                .expect("the container's block is pushed")
                .block_space_from_content = true;
        }
        compute_block_flow(tree, node_id, inputs, block_ctx)
    });
    let reverse_extent = output.size.height;
    let overflow_frame = block.overflow_frame(padding_box(output.size, block.container_border()));
    let overflow = overflow_frame.physical(output.scrollable_overflow_rect);
    let mut output =
        transpose_output_to_physical(output, right_to_left, reverse_extent, shares_parent_context);
    output.scrollable_overflow_rect = overflow;
    output.overflow_origin = crate::layout::protocol::OverflowOrigin::Physical;
    for child in block.take_placed() {
        let layout = &mut tree.nodes[child].layout;
        let overflow = block
            .child_overflow_frame(child, padding_box(layout.size, layout.border))
            .physical(layout.scrollable_overflow_rect);
        *layout = physical_layout(layout, output.size.width, right_to_left);
        layout.scrollable_overflow_rect = overflow;
        // The rows an anonymous table wraps follow the table, and were
        // offset by the location it had on the transposed axes.
        tree.offset_anonymous_table_parts(child);
    }
    output
}

/// Whether the physical width the parent of the vertical container `node_id`
/// gives it, its block size, is the one its own content gives it; see
/// [`width_follows_content`]. `inputs` are on transposed axes, where that
/// width is the known height.
fn block_size_follows_content(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
) -> bool {
    let Some(known) = inputs.known_dimensions.height else {
        return false;
    };
    if !tree
        .child_ids(node_id)
        .map(usize::from)
        .any(|child| takes_open_width_fallback(tree, child))
    {
        return false;
    }
    width_follows_content(tree, usize::from(node_id), known, |tree| {
        let probe = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Vertical,
            known_dimensions: Size {
                height: None,
                ..inputs.known_dimensions
            },
            ..inputs
        };
        // The children fit their content in no room but the one an open
        // width gives them, as when the parent measured the container.
        let frame = tree
            .context
            .transposed_blocks
            .last_mut()
            .expect("the container's block is pushed");
        let block_space = frame.block_space.take();
        let content = compute_block_flow(tree, node_id, probe, None).size.height;
        tree.context
            .transposed_blocks
            .last_mut()
            .expect("the container's block is pushed")
            .block_space = block_space;
        content
    })
}

/// Whether the vertical box `idx`, an orthogonal flow, has the physical width
/// `known` that its parent gives it because its own content gives it that
/// width. Browsers keep such a width, its block size, open for the percentage
/// widths of its horizontal children, which then resolve against the initial
/// containing block as they do while the box is measured (CSS Writing Modes 4
/// §7.3). A width the box states, or one its ratio takes from a stated
/// height, is definite. So is one its parent stretches it to, or flexes it
/// away from its content size to:
///
/// - an absolutely positioned box takes its content width when it shrinks to
///   fit;
/// - a grid item when its `justify-self` does not stretch it;
/// - an item across a column flex container when its alignment does not
///   stretch it;
/// - an item of a row flex container when its size is the content size,
///   `measure`, and either its automatic minimum size or a content basis can
///   have given it that size.
fn width_follows_content(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    known: f32,
    measure: impl FnOnce(&mut LayoutSession<'_>) -> f32,
) -> bool {
    let style = tree.physical_style(idx);
    if !style.size().width.is_auto()
        || (style.stated_aspect_ratio().is_some() && !style.size().height.is_auto())
    {
        return false;
    }
    if super::vertical_oof::has_content_decided_width(tree, idx) {
        return true;
    }
    let parent = tree.taffy_parent_of(idx).filter(|&parent| {
        tree.nodes[idx].layout_position() != Position::Absolute && !is_vertical(tree, parent)
    });
    let Some(parent) = parent else { return false };
    let container = tree.physical_style(parent);
    match tree.nodes[parent].formatting_context {
        FormattingContext::Grid => {
            use AlignItemsKeyword as Keyword;
            let justify = style
                .bridge_justify_self()
                .unwrap_or(container.justify_items());
            let margin = style.margin();
            let stretches = matches!(justify.keyword, Keyword::Stretch | Keyword::Normal);
            !stretches || margin.left.is_auto() || margin.right.is_auto()
        }
        FormattingContext::Flex if !container.flex_direction_is_row() => {
            !super::content_limits::alignment_stretches(&container, &style, false)
        }
        FormattingContext::Flex => {
            // A scroll container's automatic minimum is zero, not its content.
            let automatic_minimum =
                style.min_size().width.is_auto() && !style.overflow().x.is_scroll_container();
            let content_basis = matches!(
                style.flex_basis().expand(),
                ExpandedDimension::Auto | ExpandedDimension::MaxContent
            );
            (automatic_minimum || content_basis) && (measure(tree) - known).abs() < 0.01
        }
        _ => false,
    }
}

/// Whether the child `idx` of a vertical container resolves a percentage of
/// its width against the fallback of an open width: an in-flow horizontal
/// box with a percentage width, minimum or maximum.
fn takes_open_width_fallback(tree: &LayoutSession<'_>, idx: usize) -> bool {
    !tree.nodes[idx].is_display_none()
        && tree.nodes[idx].layout_position() != Position::Absolute
        && flows_horizontally(tree, idx)
        && has_percentage_width(tree, idx)
}

/// Whether the physical width the parent gives the vertical paragraph root
/// `node_id` is the one its own lines give it; see [`width_follows_content`].
/// `measure` lays the root out with its width open.
pub(super) fn paragraph_width_follows_content(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    known: f32,
    measure: impl FnOnce(&mut LayoutSession<'_>) -> f32,
) -> bool {
    let idx = usize::from(node_id);
    // The boxes of a paragraph are not its layout children; the element
    // children of the root stand for them.
    let children = tree.nodes[idx].children.clone();
    if !children.into_iter().any(|child| {
        tree.nodes[child].kind() == raikiri_traits::NodeKind::Element
            && takes_open_width_fallback(tree, child)
    }) {
        return false;
    }
    width_follows_content(tree, idx, known, measure)
}

/// Whether the vertical container `idx` takes the fit-content inline size
/// instead of filling its available space. Under a horizontal parent, or
/// as the root, it is an orthogonal flow, whose auto inline size is
/// fit-content (CSS Writing Modes 4 §7.3.1). Under a vertical block
/// container it fills the parent's inline size like any block-level box,
/// unless it is an atomic inline or a float, which shrinks to fit the room
/// its line or its block offers (CSS 2.1 §10.3.5, §10.3.9). One measured
/// under an intrinsic constraint has no such room: it takes the min-content
/// or max-content size that is asked for.
fn shrinks_to_fit(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> bool {
    let under_vertical = tree
        .taffy_parent_of(idx)
        .is_some_and(|parent| is_vertical(tree, parent));
    inputs.sizing_mode == SizingMode::InherentSize
        && tree.physical_style(idx).size().height.is_auto()
        && (!under_vertical
            || (fits_offered_room(tree, idx)
                && inputs.available_space.width.into_option().is_some()))
}

/// Whether `idx` is an atomic inline, whose line offers it the room net of
/// its margins. Inline tables size their columns instead.
pub(super) fn is_atomic_inline(tree: &LayoutSession<'_>, idx: usize) -> bool {
    let display = tree.nodes[idx].display();
    display.is_atomic_inline_level() && display != DisplayValue::InlineTable
}

/// Whether `idx` shrinks to fit the room net of its margins that it is
/// offered along its inline axis: an atomic inline (see [`is_atomic_inline`]),
/// or a float in a vertical block, which offers it that room. A float in a
/// horizontal block is an orthogonal flow, whose room is that of the block's
/// height. `float` does not apply to a flex or grid item nor to an absolutely
/// positioned box (CSS 2.1 §9.7, CSS Flexbox 1 §3).
pub(super) fn fits_offered_room(tree: &LayoutSession<'_>, idx: usize) -> bool {
    is_atomic_inline(tree, idx)
        || (tree.physical_style(idx).float().is_floated()
            && tree.nodes[idx].layout_position() != Position::Absolute
            && tree.taffy_parent_of(idx).is_some_and(|parent| {
                is_vertical(tree, parent)
                    && !tree.nodes[parent].display().is_flex_or_grid_container()
            }))
}

/// The fit-content size of a box along its inline axis: the max-content
/// size, unless the available space is smaller, then that space, but never
/// below the min-content size (CSS Sizing 3 §5.1). `measure` gives the size
/// the box takes under an intrinsic constraint, and `margin` is what the
/// inline margins take of `available`.
fn fit_content_size(
    tree: &mut LayoutSession<'_>,
    available: AvailableSpace,
    margin: f32,
    mut measure: impl FnMut(&mut LayoutSession<'_>, AvailableSpace) -> f32,
) -> f32 {
    let page_height = tree.fixed_page_area.unwrap_or_default().1;
    let max_content = measure(tree, AvailableSpace::MaxContent);
    // Indefinite available space falls back to the inline size of the
    // initial containing block, the page area height (CSS Writing Modes 4
    // §7.3.1).
    let available = available
        .into_option()
        .or((page_height > 0.0).then_some(page_height));
    let stretch = available.map_or(f32::INFINITY, |space| space - margin);
    if max_content <= stretch.max(0.0) {
        return max_content;
    }
    measure(tree, AvailableSpace::MinContent).max(stretch.max(0.0))
}

/// `inputs` for measuring the box along its inline axis under `available`.
fn probe_inputs(inputs: LayoutInput, available: AvailableSpace) -> LayoutInput {
    LayoutInput {
        run_mode: RunMode::ComputeSize,
        axis: RequestedAxis::Horizontal,
        available_space: Size {
            width: available,
            ..inputs.available_space
        },
        vertical_margins_are_collapsible: Line::FALSE,
        ..inputs
    }
}

/// What the inline margins of `idx` take of its available space. The
/// transposed horizontal margins are the physical top and bottom. An atomic
/// inline or a float is offered the room that is left by them already, as
/// long as the room is definite.
fn inline_margin_off_available(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> f32 {
    if fits_offered_room(tree, idx) && inputs.available_space.width.into_option().is_some() {
        return 0.0;
    }
    let margin = tree
        .physical_style(idx)
        .margin()
        .map(|margin| margin.resolve_or_zero(inputs.parent_size.height));
    margin.top + margin.bottom
}

/// The fit-content inline size of the transposed container `node_id`; see
/// [`fit_content_size`].
fn fit_content_inline_size(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
) -> f32 {
    let margin = inline_margin_off_available(tree, usize::from(node_id), &inputs);
    fit_content_size(
        tree,
        inputs.available_space.width,
        margin,
        |tree, available| {
            compute_block_flow(tree, node_id, probe_inputs(inputs, available), None)
                .size
                .width
        },
    )
}

/// What the `width` of an orthogonal flow asks for along its inline axis.
#[derive(Clone, Copy)]
enum OrthogonalWidth {
    /// `auto` or `fit-content`: the room the container leaves, but at least
    /// the min-content and at most the max-content size (CSS Writing Modes 4
    /// §7.3.1, CSS Sizing 3 §3.1.1).
    Fit,
    /// `min-content`.
    MinContent,
    /// `max-content`.
    MaxContent,
}

/// The size the `width` of `idx`, a horizontal box in a vertical container,
/// takes from its content and the room it is offered; `None` for a width that
/// does not: a length or percentage, and `fit-content()` with a limit, which
/// the leaf layout of the box sizes itself.
fn orthogonal_width(tree: &LayoutSession<'_>, idx: usize) -> Option<OrthogonalWidth> {
    match tree.physical_style(idx).size().width.expand() {
        ExpandedDimension::Auto | ExpandedDimension::FitContent => Some(OrthogonalWidth::Fit),
        ExpandedDimension::MinContent => Some(OrthogonalWidth::MinContent),
        ExpandedDimension::MaxContent => Some(OrthogonalWidth::MaxContent),
        _ => None,
    }
}

/// The room the orthogonal flow `idx` is offered along its inline axis: the
/// definite width `inputs` offer, net of its margins already; with none, the
/// width of the initial containing block within the `max-width` of its
/// parent, less the margins, the page area here.
fn orthogonal_room(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> f32 {
    if let AvailableSpace::Definite(room) = inputs.available_space.width {
        return room;
    }
    // Without a page area there is no room to limit the child to.
    let cap = tree
        .taffy_parent_of(idx)
        .and_then(|parent| crate::layout::ifc::boxes::max_width_cap(tree, parent));
    let page_width = crate::layout::ifc::boxes::open_width_room(tree, cap);
    let margin = tree
        .physical_style(idx)
        .margin()
        .map(|margin| margin.resolve_or_zero(inputs.parent_size.height));
    (page_width.unwrap_or(f32::INFINITY) - margin.left - margin.right).max(0.0)
}

/// `inputs` for the orthogonal flow `node_id`, a horizontal child of a vertical
/// paragraph root, with its fit-content width as the known width when its
/// `width` is `auto` or `fit-content` (CSS Writing Modes 4 §7.3.1), and its
/// min-content or max-content width when it is that keyword. The room is the definite width
/// `inputs` offer, net of the child's margins already; with none, the width of
/// the initial containing block less the margins, the page area here. Fixing
/// the width makes the lines of the child break at the room instead of staying
/// whole, as they do when the child is measured under its max-content size.
/// `measure` lays the child out under the probe inputs it is given.
pub(crate) fn with_orthogonal_fit_content(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    mut measure: impl FnMut(&mut LayoutSession<'_>, LayoutInput) -> LayoutOutput,
) -> LayoutInput {
    let idx = usize::from(node_id);
    if inputs.known_dimensions.width.is_some()
        || inputs.sizing_mode != SizingMode::InherentSize
        || !flows_horizontally(tree, idx)
        || tree.nodes[idx].layout_position() == Position::Absolute
    {
        return inputs;
    }
    let Some(sizing) = orthogonal_width(tree, idx) else {
        return inputs;
    };
    let width = match sizing {
        OrthogonalWidth::MinContent => {
            measure(tree, probe_inputs(inputs, AvailableSpace::MinContent))
                .size
                .width
        }
        OrthogonalWidth::MaxContent => {
            measure(tree, probe_inputs(inputs, AvailableSpace::MaxContent))
                .size
                .width
        }
        OrthogonalWidth::Fit => {
            let room = orthogonal_room(tree, idx, &inputs);
            fit_content_size(
                tree,
                AvailableSpace::Definite(room),
                0.0,
                |tree, available| measure(tree, probe_inputs(inputs, available)).size.width,
            )
        }
    };
    LayoutInput {
        known_dimensions: Size {
            width: Some(width),
            ..inputs.known_dimensions
        },
        known_dimensions_are_definite: Size {
            width: true,
            ..inputs.known_dimensions_are_definite
        },
        available_space: Size {
            width: AvailableSpace::Definite(width),
            ..inputs.available_space
        },
        ..inputs
    }
}

/// Run `layout`, the algorithm of the flex container `idx` on its own axes,
/// once [`with_atomic_fit_content`] settled its inline size at `settled` where
/// it was `given` none. The percentage edges of the items counted as zero
/// while that size was measured, and refer to it now: they are resolved
/// against its inner size, which is recorded for the items that resolve their
/// own (see [`super::flex_item_edge_basis`]). A size the container was given
/// had them resolved by its frame already.
pub(super) fn with_settled_inline_size<R>(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    given: Option<f32>,
    settled: Option<f32>,
    layout: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    let Some(width) = settled.filter(|_| given.is_none()) else {
        return layout(tree);
    };
    let inline = resolve_child_padding(tree, width);
    // Kept like the percentage bases of the container's items, which it pushes
    // and pops around the same layout.
    tree.context.settled_flex_inline_sizes.push((idx, inline));
    let result = layout(tree);
    tree.context.settled_flex_inline_sizes.pop();
    result
}

/// `inputs` of the flex or grid container `node_id` on its own axes, with
/// the fit-content inline size as the width when the container is an atomic
/// inline or a float whose inline size is `auto`. `algorithm` is the container's layout
/// algorithm, which measures the sizes.
///
/// `flex_row` is given for a row flex container, whose main axis runs along
/// its inline axis, measured on its physical axes before its frame was set up
/// (see [`FlexRowFit`]).
pub(super) fn with_atomic_fit_content(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    flex_row: Option<FlexRowFit>,
    algorithm: impl Fn(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutInput {
    let idx = usize::from(node_id);
    // A `min-content`, `max-content` or `fit-content` height reaches Taffy as
    // `auto`; the container measures the height its keyword stands for
    // itself, and is measured here only under that intrinsic request.
    if inputs.known_dimensions.width.is_some()
        || !fits_offered_room(tree, idx)
        || !shrinks_to_fit(tree, idx, &inputs)
        || tree.retained_height_keyword(idx).is_some()
    {
        return inputs;
    }
    let margin = inline_margin_off_available(tree, idx, &inputs);
    // A row container that wraps its items breaks its lines at its inline
    // size, its physical height. Taffy breaks them at the `max-height` while
    // that size is measured, as if it were the room of the content box, so the
    // probes lift it: the max-content size is that of the items on one line,
    // which the limits then clamp.
    let wrapping_row = super::wraps_along(tree, idx, true);
    let measure = |tree: &mut LayoutSession<'_>, available: AvailableSpace| {
        let floor = flex_row.and_then(|row| row.wrapping_floor);
        if available == AvailableSpace::MinContent
            && let Some(floor) = floor
        {
            return floor;
        }
        let probe = |tree: &mut LayoutSession<'_>| {
            algorithm(tree, node_id, probe_inputs(inputs, available))
                .size
                .width
                .max(floor.unwrap_or(0.0))
        };
        let lifted = |tree: &mut LayoutSession<'_>| {
            if wrapping_row {
                super::without_main_max(tree, idx, true, probe)
            } else {
                probe(tree)
            }
        };
        match flex_row {
            Some(row) if row.bounds_items => super::with_flex_item_basis_bounds(
                tree,
                node_id,
                super::RowAxis::HEIGHT_ON_OWN_AXES,
                row.cross_room,
                available,
                lifted,
            ),
            _ => lifted(tree),
        }
    };
    // A keyword `min-height` or `max-height` measures the box under the
    // intrinsic constraint it stands for, which then names the inline size
    // itself rather than a lack of room.
    let width = match inputs.available_space.width {
        space @ (AvailableSpace::MinContent | AvailableSpace::MaxContent)
            if tree.context.inline_limit_measures.last() == Some(&idx) =>
        {
            measure(tree, space)
        }
        space => fit_content_size(tree, space, margin, measure),
    };
    // The limits of the inline size are those of the physical height, whose
    // percentages refer to the height of the containing block.
    // The limits leave the box no shorter than its own padding and border.
    let width = if wrapping_row {
        let style = tree.physical_style(idx);
        let padding = style.padding().resolve_or_zero(inputs.parent_size.height);
        let border = style.border().resolve_or_zero(None);
        super::orthogonal_flow::clamp_to_height_limits(tree, idx, swap(inputs.parent_size), width)
            .max(padding.top + padding.bottom + border.top + border.bottom)
    } else {
        width
    };
    LayoutInput {
        known_dimensions: Size {
            width: Some(width),
            ..inputs.known_dimensions
        },
        known_dimensions_are_definite: Size {
            width: true,
            ..inputs.known_dimensions_are_definite
        },
        available_space: Size {
            width: AvailableSpace::Definite(width),
            ..inputs.available_space
        },
        ..inputs
    }
}

/// What the fit-content inline size of a row flex container that runs on the
/// axes of its vertical writing mode takes from its items, measured on their
/// physical axes before the container's frame is set up.
#[derive(Clone, Copy)]
pub(super) struct FlexRowFit {
    /// Whether the flex base sizes of the items are to bound their
    /// contributions to the inline sizes the fit-content size is measured from,
    /// as they bound those to the widths of a horizontal row. A measure that is
    /// itself one of the container's intrinsic heights has them bound already.
    pub(super) bounds_items: bool,
    /// The definite inner width of the container, its cross size, that its
    /// items take their width from while they are measured, if it has one.
    pub(super) cross_room: Option<f32>,
    /// The border-box min-content inline size of a container that wraps its
    /// items, that of its tallest item, as each item breaks onto a line of its
    /// own (CSS Flexbox 1 section 9.9.1). It is the container's min-content
    /// size and floors its max-content size, where Taffy sums the flex base
    /// sizes of the items of a line for both.
    pub(super) wrapping_floor: Option<f32>,
}

#[cfg(test)]
mod tests;
