mod authored;
mod break_flow;
pub(crate) use break_flow::block_in_inline_wrapper;
mod column_line_boxes;
mod column_lines;
mod constrained_chain;
pub(crate) use constrained_chain::piece_end;
mod lineless;
mod paged_spanning;
mod paragraph_group;
pub(super) mod paragraph_spanners;
mod rows;
pub(super) mod spanning;
mod stream;
mod vertical;

pub(crate) use column_line_boxes::record_out_of_flow_boxes_on_column_lines;

use authored::AuthoredBox;
use raikiri_layout_geometry::Edges;
use std::collections::HashMap;

use super::*;
use crate::layout::context::LayoutSession;
use crate::layout::protocol::{
    AvailableSpace, CollapsibleMarginSet, LayoutInput, LayoutOutput, NodeId, RequestedAxis,
    RunMode, SizingMode,
};
use crate::layout::style_views::ReadRole;
use crate::node::FormattingContext;
use raikiri_layout_geometry::{BoxLayout, Line, Point, Size};
use raikiri_layout_style::LayoutStyleView;
use raikiri_layout_style::values::{
    AlignContentKeyword, AlignItems, BoxSizing, Clear, Contain, Dimension, Direction, Display,
    ExpandedDimension, ExpandedLengthPercentage, Float, LengthPercentage, LengthPercentageAuto,
    MaybeResolve, Overflow, Position, ResolveOrZero,
};

pub(super) use paged_spanning::{
    FragmentEdits, paginate_spanning_columns, release_unspanned_groups,
};

/// The style `idx` lays out with: its computed values with the overrides the
/// layout passes have applied.
fn style_of<'a>(tree: &'a LayoutSession<'_>, idx: usize) -> LayoutStyleView<'a> {
    tree.query_style(idx, ReadRole::CoreContainer)
}

/// The node or generated box that `idx` names.
fn layout_node(tree: &Document, idx: usize) -> &crate::node::Node {
    tree.nodes
        .layout_node(idx)
        .expect("a laid-out box has a node")
}

/// Whether a rendered element child of `node_id` in flow with its columns is
/// a float that the column strategies can lay out: the container holds no
/// inline content of its own, which wraps beside the float on the block
/// layout, and its other children hold no float and no block-direction
/// margin, which adjoins and collapses with the margin of a sibling on the
/// block layout but not on the column strategies.
fn multicol_has_direct_float(tree: &LayoutSession<'_>, node_id: usize) -> bool {
    if tree.nodes[node_id].ifc.is_some() {
        return false;
    }
    let rendered: Vec<usize> = float_flow_children(tree, node_id)
        .0
        .into_iter()
        .filter(|&child| {
            let node = &tree.nodes[child];
            node.is_in_document() && node.kind() == NodeKind::Element && !node.is_display_none()
        })
        .collect();
    let (floats, others): (Vec<usize>, Vec<usize>) = rendered
        .into_iter()
        .partition(|&child| is_floated(tree, child));
    !floats.is_empty()
        && !others
            .iter()
            .any(|&child| multicol_subtree_has_float_or_block_margin(tree, child))
}

/// The children of `node_id` that the columns place as its own, with the
/// children of each transparent wrapper that holds a float in place of the
/// wrapper (see [`is_transparent_float_wrapper`]), and those wrappers, outer
/// ones first. Such a wrapper has no box of its own to break: its children
/// lay out and break between the columns as the container's own do, the
/// lines after a float in it beside that float.
fn float_flow_children(tree: &LayoutSession<'_>, node_id: usize) -> (Vec<usize>, Vec<usize>) {
    let mut children = Vec::new();
    let mut wrappers = Vec::new();
    let mut pending: Vec<usize> = flow_children(tree, node_id).into_iter().rev().collect();
    while let Some(child) = pending.pop() {
        if wrappers.len() < MAX_TRANSPARENT_WRAPPERS && is_transparent_float_wrapper(tree, child) {
            wrappers.push(child);
            pending.extend(flow_children(tree, child).into_iter().rev());
        } else {
            children.push(child);
        }
    }
    (children, wrappers)
}

/// How many transparent wrappers [`float_flow_children`] opens, and how deep
/// [`is_transparent_float_wrapper`] looks for a float. The ones past it stay
/// boxes the columns place whole.
const MAX_TRANSPARENT_WRAPPERS: usize = 64;

/// Whether `id` is a block in flow that takes the whole width of its column
/// and has no margin, padding, border or background, nor anything else of
/// its own that the columns would have to break, start or end, and that holds
/// a rendered float among its children or those of such a wrapper inside it.
/// Its floats float in the formatting context of the container's columns.
fn is_transparent_float_wrapper(tree: &LayoutSession<'_>, id: usize) -> bool {
    if !is_transparent_wrapper(tree, id) {
        return false;
    }
    let mut pending = vec![(id, 1usize)];
    while let Some((wrapper, depth)) = pending.pop() {
        for child in flow_children(tree, wrapper) {
            let node = &tree.nodes[child];
            if !node.is_in_document() || node.is_display_none() {
                continue;
            }
            if is_floated(tree, child) {
                return true;
            }
            if depth < MAX_TRANSPARENT_WRAPPERS && is_transparent_wrapper(tree, child) {
                pending.push((child, depth + 1));
            }
        }
    }
    false
}

/// Whether `id` is a block in flow with no box of its own for the columns to
/// break, in the direction of its parent: see
/// [`is_transparent_float_wrapper`].
fn is_transparent_wrapper(tree: &LayoutSession<'_>, id: usize) -> bool {
    let node = layout_node(tree, id);
    if !node.is_in_document()
        || node.is_display_none()
        || node.display() != DisplayValue::Block
        || node.roots_block_context()
        || node.layout_position() != Position::Static
        || node.paints_background_color
        // A break the wrapper forces around itself would go with its
        // children, which take its place. One it avoids goes with them
        // (see `avoids_break_before`).
        || forces_break_in_columns(node.break_before)
        || forces_break_in_columns(node.break_after)
        || !paragraph_group::is_flow_wrapper(tree, id)
        || !paragraph_group::height_follows_content(tree, id)
    {
        return false;
    }
    let style = style_of(tree, id);
    let zero = LengthPercentageAuto::length(0.0);
    let margin = style.margin();
    [margin.top, margin.bottom, margin.left, margin.right]
        .iter()
        .all(|side| *side == zero)
        && style.padding() == Edges::splat(LengthPercentage::ZERO)
        && style.border() == Edges::splat(LengthPercentage::ZERO)
        && style.size().width.is_auto()
        // Its children take the place of their own in the columns, at the
        // column width, so the wrapper must be as wide as its column.
        && layout_node(tree, id).multicol_auto_width
        && {
            let minimum: Dimension = style.min_size().width.into();
            minimum.is_auto() || style_dimension_length(minimum) == Some(0.0)
        }
        && style.max_size().width.is_auto()
        // An aspect ratio gives the wrapper a height of its own, which its
        // children alone would not take up.
        && style.aspect_ratio().is_none()
        // The columns place the boxes they hold by the container's direction,
        // so a wrapper of another direction keeps its own placement.
        && tree
            .parent_of(id)
            .is_none_or(|parent| style_of(tree, parent).direction() == style.direction())
}

/// Whether `idx` is a float.
fn is_floated(tree: &LayoutSession<'_>, idx: usize) -> bool {
    style_of(tree, idx).float().is_floated()
}

/// How far block flow moved a box right for its `position: relative` insets
/// when the container's content box is `width` wide. Block flow places a
/// sticky box without an offset. This is the left-to-right offset that block
/// flow gives a child.
fn relative_inline_offset(style: &LayoutStyleView<'_>, width: f32) -> f32 {
    relative_offset_in(style, width, false)
}

/// The inline offset of a `position: relative` box whose containing block is
/// `width` wide: `left` wins over `right`, unless the containing block is
/// right-to-left (CSS 2, 9.4.3).
fn relative_offset_in(style: &LayoutStyleView<'_>, width: f32, rtl: bool) -> f32 {
    if style.position() != Position::Relative {
        return 0.0;
    }
    let inset = style.inset();
    let resolve = |value: LengthPercentageAuto| value.maybe_resolve(Some(width));
    let left = resolve(inset.left);
    let right = resolve(inset.right).map(|right| -right);
    if rtl { right.or(left) } else { left.or(right) }.unwrap_or(0.0)
}

/// Give a multicol container whose `width` is `min-content`, `max-content` or
/// `fit-content` the border-box width the keyword makes, which its columns
/// are sized from; without it they would be sized from the room the container
/// is offered. The block algorithm measures the container the same way when
/// it gets no width.
fn with_keyword_width(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    mut inputs: LayoutInput,
) -> LayoutInput {
    use raikiri_layout_style::values::ExpandedDimension as Keyword;
    if inputs.known_dimensions.width.is_some() {
        return inputs;
    }
    let space = match style_of(tree, usize::from(node_id)).size().width.expand() {
        Keyword::MinContent => AvailableSpace::MinContent,
        Keyword::MaxContent => AvailableSpace::MaxContent,
        Keyword::FitContent
        | Keyword::FitContentPx(_)
        | Keyword::FitContentPercent(_)
        | Keyword::FitContentCalc(_) => inputs.available_space.width,
        _ => return inputs,
    };
    let mut measure = |space: AvailableSpace| {
        let mut probe = inputs;
        probe.run_mode = RunMode::ComputeSize;
        probe.axis = RequestedAxis::Horizontal;
        probe.available_space.width = space;
        crate::layout::dispatch::block_layout(tree, node_id, probe, None)
            .size
            .width
    };
    let width = match space {
        AvailableSpace::Definite(room) => {
            let max_content = measure(AvailableSpace::MaxContent);
            max_content
                .min(room)
                .max(measure(AvailableSpace::MinContent))
        }
        keyword => measure(keyword),
    };
    inputs.known_dimensions.width = Some(width);
    inputs.known_dimensions_are_definite.width = true;
    inputs
}

/// The layout of a vertical multicol container whose content is its own
/// paragraph, in columns; `None` for any other box.
pub(crate) fn vertical_own_paragraph(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
) -> Option<LayoutOutput> {
    let index = usize::from(node_id);
    // Past the record limit, the ordinary layout takes the container.
    let style = tree
        .nodes
        .multicol_style(index)
        .filter(|_| !tree.fragment_tree.limit_exceeded)?;
    clear_vertical_gaps(tree, index, inputs);
    let children = vertical::supported(tree, index)?;
    let inputs = with_keyword_width(tree, node_id, inputs);
    vertical::layout(tree, node_id, inputs, style, &children)
}

/// Forget the column gaps of the last vertical layout of `index` before a
/// layout, which records them again only when it places the columns.
fn clear_vertical_gaps(tree: &mut LayoutSession<'_>, index: usize, inputs: LayoutInput) {
    if inputs.run_mode == RunMode::PerformLayout
        && let Some(results) = tree.nodes.existing_column_results_mut(index)
    {
        results.vertical_column_gaps.clear();
        results.row_column_gaps = None;
        results.column_row_gaps.clear();
    }
}

/// Dispatch a multicolumn container through the nested fragmentation seam.
///
/// Taffy still resolves the ordinary box and intrinsic sizes, while this
/// seam owns child placement, fragmentainer breaks, and fragment-tree
/// records. Cases that no column strategy supports keep the ordinary block
/// layout.
// cov:ignore: nested recursive layout is exercised by the ignored nested WPT reftests.
pub(crate) fn compute_multicol_layout(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    block_ctx: Option<&mut BlockContext<'_>>,
) -> LayoutOutput {
    let index = usize::from(node_id);
    if tree.fragment_tree.limit_exceeded {
        return crate::layout::dispatch::block_layout(tree, node_id, inputs, block_ctx);
    }
    let Some(style) = tree.nodes.multicol_style(index) else {
        return crate::layout::dispatch::block_layout(tree, node_id, inputs, block_ctx);
    };
    let inputs = with_keyword_width(tree, node_id, inputs);
    clear_vertical_gaps(tree, index, inputs);
    // A vertical container divides its physical height into columns.
    if let Some(children) = vertical::supported(tree, index)
        && let Some(output) = vertical::layout(tree, node_id, inputs, style, &children)
    {
        return output;
    }
    // Columns of a height of their own, or that wrap, form rows.
    if let Some(children) = rows::supported(tree, index)
        && let Some(output) = rows::layout(tree, node_id, inputs, style, &children)
    {
        return output;
    }
    // The height of an auto-height container is that of its balanced
    // columns, which a flex line or a grid row measures it by. Only a layout
    // balances them, so a measure of that height lays the columns out. The
    // layout that places the container afterwards retires the fragments this
    // one recorded, as it does those of any earlier layout of the container.
    if inputs.run_mode == RunMode::ComputeSize
        && inputs.axis == RequestedAxis::Vertical
        && inputs.known_dimensions.height.is_none()
        && !style.height_definite
    {
        let mut layout = inputs;
        layout.run_mode = RunMode::PerformLayout;
        return compute_multicol_layout(tree, node_id, layout, block_ctx);
    }
    #[cfg(test)]
    crate::layout::test_support::MULTICOL_LAYOUTS.with(|count| count.set(count.get() + 1));

    // Taffy supplies the used border-box width to a block child. Do not fall
    // back to the page width when a nested box is measured: that would make a
    // nested percentage gap resolve against the wrong containing block.
    let parent_width = inputs.parent_size.width;
    let available_width = inputs
        .known_dimensions
        .width
        .or(match inputs.available_space.width {
            AvailableSpace::Definite(value) => Some(value),
            AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
        })
        .or_else(|| {
            multicol_definite_dimension(tree, style_of(tree, index).size().width, parent_width)
        })
        .unwrap_or(0.0);
    // A row flex container or a grid container stretches an auto-height
    // item to its line or area, a column flex container grows or bases
    // it on its flex properties, and an absolutely positioned box with
    // both block insets fills its containing block. A definite height
    // bounds the columns; under an auto-height flex line the columns
    // balance and the container takes the stretched height as a minimum.
    // Other known heights come from the item's own content and are
    // rebalanced here.
    let css = style_of(tree, index);
    let positioned = tree.nodes[index].layout_position() == Position::Absolute;
    let inset = css.inset();
    let inset_height = positioned && !inset.top.is_auto() && !inset.bottom.is_auto();
    // The layout mode of the container that places this box in flow.
    let placement = tree.parent_of(index).filter(|_| !positioned).map(|parent| {
        let container = style_of(tree, parent);
        let margins = css.margin();
        let stretched = !margins.top.is_auto()
            && !margins.bottom.is_auto()
            && matches!(
                css.align_self().or(Some(container.align_items())),
                None | Some(AlignItems::STRETCH | AlignItems::NORMAL)
            );
        match tree.nodes[parent].formatting_context {
            FormattingContext::Flex if container.flex_direction_is_row() => {
                FlowPlacement::Stretched(stretched)
            }
            FormattingContext::Flex => FlowPlacement::ColumnFlex {
                flexed: css.flex_grow() > 0.0 || css.flex_basis() != Dimension::auto(),
            },
            FormattingContext::Grid => FlowPlacement::Stretched(stretched),
            _ => FlowPlacement::Stretched(false),
        }
    });
    let stretched_height = inputs.known_dimensions.height.is_some()
        && (inset_height
            || matches!(
                placement,
                Some(FlowPlacement::Stretched(true) | FlowPlacement::ColumnFlex { flexed: true })
            ));
    let available_height = if style.height_definite {
        multicol_definite_dimension(
            tree,
            style_of(tree, index).size().height,
            inputs.parent_size.height,
        )
        .or(inputs.known_dimensions.height)
        .map(|height| {
            multicol_authored_content_height(tree, index, height, parent_width, available_width)
        })
    } else if stretched_height
        && (!matches!(placement, Some(FlowPlacement::Stretched(_)))
            || (inputs.parent_size.height.is_some() && inputs.known_dimensions_are_definite.height))
    {
        // An auto-height flex line supplies a content-derived target size,
        // which must not prevent its columns from balancing. A definite
        // parent or grid area can constrain the columns instead.
        // A known size from flex/grid placement is already a border-box
        // size, independent of the authored box-sizing value.
        let css = style_of(tree, index);
        let basis = parent_width.unwrap_or(available_width).max(0.0);
        let (padding, border) = (css.padding(), css.border());
        let insets = multicol_resolve_inset(tree, padding.top, basis)
            + multicol_resolve_inset(tree, padding.bottom, basis)
            + multicol_resolve_inset(tree, border.top, basis)
            + multicol_resolve_inset(tree, border.bottom, basis);
        inputs
            .known_dimensions
            .height
            .map(|height| (height - insets).max(0.0))
    } else {
        None
    };
    let Some(context) = FragmentationContext::resolve(available_width, available_height, style)
    else {
        return crate::layout::dispatch::block_layout(tree, node_id, inputs, block_ctx);
    };

    // Keep the existing foundational post-pass authoritative for standalone
    // multicol boxes and for deferred out-of-flow cases. The custom path is
    // entered only at a real nested block-flow boundary.
    // A logical min-block-size + break-inside:avoid child with no direct
    // line-break flow stays off the custom path: children that hold no lines
    // are sliced at the column edges, and any other such child keeps the
    // foundational block projection, which preserves the item's unfragmented
    // minimum before the column offsets below. Text-bearing children retain
    // the existing custom line-range projection.
    let span_scope = flow_children(tree, index)
        .into_iter()
        .any(|child| spanning::is_spanner(tree, child));
    let custom_scope = (span_scope
        || tree.context.fragmentation_stack.is_empty()
            && (multicol_has_nested_descendant(tree, index)
                || (multicol_has_direct_block_child(tree, index)
                    && style_of(tree, index).size().height == Dimension::auto())
                || multicol_has_direct_break_flow(tree, index)
                || multicol_has_direct_float(tree, index))
        || !tree.context.fragmentation_stack.is_empty())
        && (!multicol_has_min_constrained_child(tree, index)
            || multicol_has_direct_break_flow(tree, index))
        && style.horizontal
        && !multicol_has_out_of_flow_descendant(tree, index);
    // A definite-height container of paragraphs breaks them between lines
    // too.
    let definite_paragraphs = !custom_scope
        && !span_scope
        && tree.context.fragmentation_stack.is_empty()
        && style.horizontal
        && available_height.is_some_and(|height| height > 0.0)
        && multicol_has_direct_block_child(tree, index)
        && multicol_has_only_paragraph_children(
            tree,
            index,
            context.column_fill != ColumnFillValue::Auto,
        )
        && !multicol_has_out_of_flow_descendant(tree, index);
    // Children that hold no lines are sliced at the column edges, in a
    // nested container as well as an outermost one. Only an outermost
    // container also slices the blocks that wrappers hold.
    let slice_wrappers = tree.context.fragmentation_stack.is_empty();
    let lineless_children = (inputs.run_mode == RunMode::PerformLayout
        && !span_scope
        && style.horizontal)
        .then(|| {
            if slice_wrappers {
                lineless::supported_with_wrappers(tree, index)
            } else {
                lineless::supported(tree, index, true)
            }
        })
        .flatten()
        // A nested column container stays whole only in columns that grow
        // to fit it. A definite height the container is given limits
        // them, so the strategies that cut it take over.
        .filter(|children| {
            available_height.is_none() || !lineless::holds_unbroken_column_container(tree, children)
        });
    // A nested container whose children are sliced only because they hold
    // absolutely positioned boxes.
    let nested_out_of_flow = lineless_children.is_some()
        && !tree.context.fragmentation_stack.is_empty()
        && lineless::supported(tree, index, false).is_none();
    // A nested container that turns out taller than its outer column falls
    // back to the custom path, which also breaks it at the outer column end.
    let nested_fallback = custom_scope && !tree.context.fragmentation_stack.is_empty();
    let mut custom_scope = custom_scope && lineless_children.is_none();
    let stack_depth = tree.context.fragmentation_stack.len();
    let outer_height = stack_depth
        .checked_sub(1)
        .and_then(|outer| tree.context.fragmentation_stack[outer].available_height);
    // A container with a column container inside it lays its children out
    // again in its columns after the pass across its whole width below.
    let relays_out_children = custom_scope
        && inputs.run_mode == RunMode::PerformLayout
        && multicol_has_nested_descendant(tree, index);
    let deferred = tree.context.columns_relayout_pending;
    let deferred_before = tree.context.columns_deferred_layouts;
    tree.context.fragmentation_stack.push(context);
    tree.context.columns_relayout_pending = deferred || relays_out_children;
    let (mut output, mut oof_deferred) =
        crate::layout::dispatch::block_layout_deferring_local_oof(tree, node_id, inputs, block_ctx);
    // Only boxes that leave the columns wait for them. The others are placed
    // now, as the strategies cut those inside the boxes in flow with them.
    if oof_deferred
        && !tree
            .children_through_contents(index)
            .into_iter()
            .any(|child| {
                leaves_the_columns(tree, child)
                    || !paragraphs_with_out_of_flow_lines(tree, child).is_empty()
            })
    {
        crate::layout::dispatch::finish_block_local_oof(tree, node_id, &inputs, &mut output);
        oof_deferred = false;
    }
    // Where the pass across the whole width put the boxes in flow, which the
    // columns below may move, with the static positions of the out-of-flow
    // boxes after them.
    let mut pass = FlowPass::record(tree, index, &output, oof_deferred, &inputs);
    tree.context.columns_relayout_pending = deferred;
    // Block layout has placed the children again, with the offsets of their
    // insets, which a column strategy below leaves out when it places them.
    if inputs.run_mode == RunMode::PerformLayout {
        for child in flow_children(tree, index) {
            tree.nodes[child].needs_relative_block_paint_offset = false;
        }
    }
    if tree.fragment_tree.limit_exceeded {
        tree.context.fragmentation_stack.truncate(stack_depth);
        return pass.finish(tree, node_id, &inputs, output);
    }
    // The size of a box with a definite height does not depend on its
    // columns, and the container that lays it out again settles them then.
    // What the caches of the boxes inside hold was laid out before the pass
    // above, which has replaced their lines and fragments. A layout that does
    // not go through the cache of this box leaves it to this call to drop them.
    if deferred && inputs.run_mode == RunMode::PerformLayout && available_height.is_some() {
        tree.context.fragmentation_stack.truncate(stack_depth);
        tree.context.columns_deferred_layouts += 1;
        tree.cache_clear_subtree(NodeId::from(index));
        return pass.finish(tree, node_id, &inputs, output);
    }
    // The columns below are settled by the end of this layout if it lays its
    // children out again.
    if relays_out_children {
        tree.context.columns_deferred_layouts = deferred_before;
    }
    // Columns sliced here are not cut again at the end of an outer column,
    // so such a container keeps the nested strategies from the start unless
    // it starts the outer columns and fits in the first one.
    let lineless_children = lineless_children.filter(|_| {
        !nested_out_of_flow
            || lineless::starts_the_outer_columns(tree, index)
                && outer_height.is_some_and(|outer| output.size.height <= outer + lineless::EPSILON)
    });
    custom_scope |= definite_paragraphs && lineless_children.is_none();
    // Balanced columns that only a maximum height bounds balance as those of
    // an auto height do, up to that height. Columns stretched to a size their
    // parent gives, and columns nested in others, keep to the height of the
    // content laid out across the container instead.
    let bounded_by_maximum = available_height.is_none()
        && style.column_fill != ColumnFillValue::Auto
        && !stretched_height
        && stack_depth == 0
        && !multicol_has_nested_descendant(tree, index);
    let fragmentainer_height = available_height.or_else(|| {
        multicol_max_fragmentainer_height(
            tree,
            index,
            output.size.height,
            !bounded_by_maximum,
            inputs.parent_size.height,
            parent_width,
        )
    });
    let bounded_by_maximum = bounded_by_maximum && fragmentainer_height.is_some();
    // Children that hold no lines are sliced below instead, minimum and all,
    // unless the slicing fails.
    if lineless_children.is_none() {
        space_min_constrained_children(
            tree,
            index,
            available_height,
            style.height_definite,
            &mut output.size.height,
        );
    }
    let break_flow_scope =
        !span_scope && lineless_children.is_none() && break_flow::supports(tree, index, context);
    let constrained_chain = (inputs.run_mode == RunMode::PerformLayout
        && !custom_scope
        && !break_flow_scope
        && lineless_children.is_none()
        && available_height.is_some_and(|height| height > 0.0)
        && style.horizontal
        && !multicol_has_out_of_flow_descendant(tree, index))
    .then(|| constrained_chain::supported(tree, index))
    .flatten();
    // Inspect fresh child layouts before opting a definite-height plain block
    // chain into fragmentation. A chain may end in a paragraph with atomic
    // inlines, which go to the columns of their lines. Constrained children
    // and other boxes in a paragraph keep their foundational placement path.
    let plain_block_scope = inputs.run_mode == RunMode::PerformLayout
        && !custom_scope
        && !break_flow_scope
        && lineless_children.is_none()
        && available_height.is_some_and(|height| height > 0.0)
        && style.horizontal
        && !multicol_has_out_of_flow_descendant(tree, index)
        && (multicol_has_plain_paragraph_chain(tree, index)
            || multicol_has_one_wrapped_paragraph(tree, index));
    if (custom_scope
        || break_flow_scope
        || plain_block_scope
        || constrained_chain.is_some()
        || lineless_children.is_some())
        && inputs.run_mode == RunMode::PerformLayout
    {
        // Taffy's input width is normally already the content width for this
        // bridge. Correct it for authored padding/border before deriving the
        // child column width, so percentage gaps use the used content box.
        let content_width = multicol_content_width(tree, index, output.size.width, parent_width);
        let resolved = FragmentationContext::resolve(content_width, fragmentainer_height, style)
            .unwrap_or(context);
        if let Some(active) = tree.context.fragmentation_stack.last_mut() {
            *active = resolved;
        }
        // The parent writes the container's layout after this callback.
        // Resolve insets from the used percentage basis before placing children.
        let css = style_of(tree, index);
        let (padding, border) = (css.padding(), css.border());
        let basis = parent_width.unwrap_or(output.size.width).max(0.0);
        let content_origin = Point {
            x: multicol_resolve_inset(tree, padding.left, basis)
                + multicol_resolve_inset(tree, border.left, basis),
            y: multicol_resolve_inset(tree, padding.top, basis)
                + multicol_resolve_inset(tree, border.top, basis),
        };
        let block_end_inset = multicol_resolve_inset(tree, padding.bottom, basis)
            + multicol_resolve_inset(tree, border.bottom, basis);
        pass.columns = Some(ColumnBox {
            origin: content_origin,
            context: resolved,
        });
        // The authored minimum border-box height of the container.
        let minimum = multicol_definite_dimension(
            tree,
            css.min_size().height.into(),
            inputs.parent_size.height,
        )
        .map_or(0.0, |height| {
            if css.box_sizing() == TaffyBoxSizing::BorderBox {
                height
            } else {
                height
                    + multicol_resolve_inset(tree, padding.top, basis)
                    + multicol_resolve_inset(tree, padding.bottom, basis)
                    + multicol_resolve_inset(tree, border.top, basis)
                    + multicol_resolve_inset(tree, border.bottom, basis)
            }
        });
        // A box stretched to an auto-height flex line or grid area balances
        // its columns as usual and then takes the size it was stretched to,
        // like a minimum height: the columns do not fill it.
        let minimum = match inputs.known_dimensions.height {
            Some(height) if stretched_height && available_height.is_none() => minimum.max(height),
            _ => minimum,
        };
        let lineless_definite = available_height.is_some() || stretched_height;
        // An auto-basis item of a column flex container that does not grow
        // keeps its content height unless flexing shrinks it, so its known
        // height bounds the balanced columns like a maximum height.
        let flexed_maximum = inputs
            .known_dimensions
            .height
            .filter(|_| matches!(placement, Some(FlowPlacement::ColumnFlex { flexed: false })))
            .map(|height| (height - content_origin.y - block_end_inset).max(0.0));
        let lineless_maximum = match (fragmentainer_height, flexed_maximum) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        // Columns that fill in turn up to a maximum height are as tall as
        // their content, up to that height. Content that overflows a
        // container the stream slices counts there, though the layout of the
        // container's own height leaves it out, so the stream bounds such
        // columns by the maximum alone.
        let reach_maximum = (available_height.is_none()
            && style.column_fill == ColumnFillValue::Auto
            && !stretched_height
            && stack_depth == 0
            && !multicol_has_nested_descendant(tree, index))
        .then(|| {
            multicol_max_fragmentainer_height(
                tree,
                index,
                output.size.height,
                false,
                inputs.parent_size.height,
                parent_width,
            )
        })
        .flatten()
        .map(|maximum| flexed_maximum.map_or(maximum, |flexed| maximum.min(flexed)));
        let block_size = output.size;
        // The columns are laid out from `content_origin` and end
        // `block_end_inset` above the border box end. An aligned layout moves
        // the origin and shrinks that inset by the same amount, which keeps
        // the column height that percentages resolve against.
        let lay_out_columns = |tree: &mut LayoutSession<'_>,
                               content_origin: Point<f32>,
                               block_end_inset: f32,
                               output: &mut LayoutOutput| {
            if let Some(children) = &lineless_children {
                lineless::layout(
                    tree,
                    index,
                    children,
                    resolved,
                    block_size,
                    content_origin,
                    block_end_inset,
                    minimum,
                    lineless_definite,
                    lineless_maximum,
                    reach_maximum,
                    outer_height,
                    slice_wrappers,
                )
                .unwrap_or_else(|| {
                    // A nested column container that the stream could not keep
                    // whole is cut at the outer column ends there instead.
                    if nested_fallback || lineless::holds_unbroken_column_container(tree, children)
                    {
                        return relayout_nested_multicol_children(
                            tree,
                            node_id,
                            resolved,
                            block_size,
                            fragmentainer_height.is_some(),
                            bounded_by_maximum,
                            content_origin,
                            block_end_inset,
                        );
                    }
                    space_min_constrained_children(
                        tree,
                        index,
                        available_height,
                        style.height_definite,
                        &mut output.size.height,
                    );
                    output.size.height
                })
            } else if let Some(chain) = &constrained_chain {
                constrained_chain::layout(tree, index, chain, resolved, block_size, content_origin)
                    .unwrap_or(output.size.height)
            } else if break_flow_scope {
                break_flow::layout(tree, index, resolved, block_size, content_origin)
            } else {
                relayout_nested_multicol_children(
                    tree,
                    node_id,
                    resolved,
                    block_size,
                    fragmentainer_height.is_some(),
                    bounded_by_maximum,
                    content_origin,
                    block_end_inset,
                )
            }
        };
        // `align-content` moves the rows of columns as a whole within the
        // content box (CSS Box Alignment 3 §5.1), so the columns are laid out
        // again from the aligned start once their content is known. The
        // layouts of the boxes inside are kept to lay them out from the same
        // state. Vertical columns are not supported here.
        let align_content = style_of(tree, index).align_content();
        let before_columns = (!tree.nodes[index].used_writing_mode.is_vertical()
            && align_content.keyword != AlignContentKeyword::Normal)
            .then(|| {
                (
                    subtree_layouts(tree, index),
                    tree.fragment_tree.records_of(index).len(),
                    tree.fragment_tree.break_tokens.len(),
                )
            });
        let mut used_height = lay_out_columns(tree, content_origin, block_end_inset, &mut output);
        // Balanced columns size an auto-height container even under a
        // maximum height, which only bounds the balanced columns. Columns
        // sliced inside a height that layout fixed, such as the size a flex
        // line stretched the box to, leave the container that height.
        let balances_height = if lineless_children.is_some() {
            !lineless_definite
        } else {
            fragmentainer_height.is_none() || bounded_by_maximum
        };
        // Only one row of columns that this layout placed is aligned: a
        // strategy that gave up placed none, and a container broken across
        // outer fragmentainers has a record in each.
        if let Some((layouts, records, breaks)) = before_columns
            && let Some(end) = column_content_extent(tree, index, records)
        {
            // Balanced columns are as tall as their content, so only a
            // minimum height leaves room, and never less than none: the
            // container grows to hold them. Columns of a set height end where
            // the border box of the lowest box in them ends, as in Chromium:
            // a trailing margin is left out, as the end of a column
            // truncates it.
            let free = if balances_height {
                (minimum - used_height).max(0.0)
            } else {
                output.size.height - block_end_inset - end
            };
            let offset =
                crate::layout::dispatch::block_flow::content_alignment_offset(align_content, free);
            if offset != 0.0 {
                output.size = block_size;
                for (node, layout) in layouts {
                    tree.nodes[node].cache.clear();
                    tree.context.variant_caches.forget(node);
                    tree.set_unrounded_layout(NodeId::from(node), &layout);
                }
                tree.fragment_tree.break_tokens.truncate(breaks);
                let block_pass = block_pass_alignment(tree, index, content_origin.y);
                let records = tree.fragment_tree.records_of(index).len();
                let aligned = Point {
                    x: content_origin.x,
                    y: content_origin.y + offset,
                };
                used_height = lay_out_columns(tree, aligned, block_end_inset - offset, &mut output);
                if column_content_extent(tree, index, records).is_some() {
                    pass.leading_shift = offset - block_pass;
                }
            }
        }
        if balances_height {
            // A maximum height only bounds the balanced columns.
            let maximum = fragmentainer_height
                .filter(|_| bounded_by_maximum)
                .map_or(f32::INFINITY, |height| {
                    height + content_origin.y + block_end_inset
                });
            output.size.height = used_height.min(maximum).max(minimum);
        }
        // The principal fragment paints the same border box that the parent
        // receives, even when the balanced column content is shorter.
        if balances_height || stretched_height {
            for fragment in &mut tree.fragment_tree.fragments {
                if fragment.node_id == index && fragment.parent.is_none() {
                    fragment.rect.height = output.size.height;
                }
            }
        }
    }
    // Truncating to the depth captured on entry keeps the stack balanced if a
    // future child strategy starts pushing a nested context of its own.
    tree.context.fragmentation_stack.truncate(stack_depth);
    pass.finish(tree, node_id, &inputs, output)
}

/// How far the pass across the whole width of the multicol container `index`
/// moved its content by `align-content`: where the highest box in flow starts
/// below the content box top `content_top`, margin and all.
fn block_pass_alignment(tree: &LayoutSession<'_>, index: usize, content_top: f32) -> f32 {
    flow_children(tree, index)
        .into_iter()
        .filter(|&child| {
            is_rendered_element(tree, child)
                && tree.nodes[child].layout_position() != Position::Absolute
        })
        .map(|child| {
            let layout = tree.nodes[child].layout;
            layout.location.y - layout.margin.top - content_top
        })
        .reduce(f32::min)
        .unwrap_or(0.0)
}

/// The layouts of the boxes inside `index`.
fn subtree_layouts(tree: &LayoutSession<'_>, index: usize) -> Vec<(usize, BoxLayout)> {
    let mut pending = tree.nodes[index].children.clone();
    let mut layouts = Vec::new();
    while let Some(node) = pending.pop() {
        layouts.push((node, tree.nodes[node].layout));
        pending.extend(tree.nodes[node].children.iter().copied());
    }
    layouts
}

/// Where the boxes the columns of the multicol container `index` placed end,
/// from the top of its border box: the lowest border-box edge among the
/// records under the one record of the container from its `from`th on that
/// is still live. `None` when there is no such single record, or nothing
/// under it.
fn column_content_extent(tree: &LayoutSession<'_>, index: usize, from: usize) -> Option<f32> {
    let fragments = &tree.fragment_tree;
    let mut placed = fragments.records_of(index)[from..]
        .iter()
        .filter(|&&record| !fragments.is_retired(record));
    let &container = placed.next().filter(|_| placed.next().is_none())?;
    fragments
        .children_of(container)
        .iter()
        .filter(|&&record| !fragments.is_retired(record))
        .map(|&record| {
            let rect = fragments.fragments[record].rect;
            rect.y + rect.height
        })
        .reduce(f32::max)
}

/// What the block pass across the whole width of a multicol container gave
/// the out-of-flow boxes inside it, which it leaves unplaced until the columns
/// settle the height of the container and the places of the boxes in flow.
struct FlowPass {
    /// Whether the pass left the out-of-flow boxes to [`FlowPass::finish`].
    deferred: bool,
    /// The border-box height the pass gave the container.
    height: f32,
    /// The element children in flow, with the location and the size the
    /// pass gave each.
    locations: HashMap<usize, (Point<f32>, Size<f32>)>,
    /// Where the content box starts and ends and the columns, when a column
    /// strategy lays the children out again.
    columns: Option<ColumnBox>,
    /// How far content alignment moved the columns past where the pass put
    /// the start of the content, which moves the static position of a box
    /// before every box in flow.
    leading_shift: f32,
}

/// The columns of a multicol container inside its border box.
#[derive(Clone, Copy)]
struct ColumnBox {
    /// The offset of the content box from the border box.
    origin: Point<f32>,
    /// The columns.
    context: FragmentationContext,
}

impl ColumnBox {
    /// The index of the column whose inline extent holds `x`, an offset from
    /// the start of the content box.
    fn index_at(&self, x: f32) -> usize {
        let context = self.context;
        let pitch = (context.column_width + context.column_gap).max(f32::EPSILON);
        let steps = if context.rtl {
            ((context.available_width - context.column_width - x) / pitch - 0.01).ceil()
        } else {
            ((x + 0.01) / pitch).floor()
        };
        steps.clamp(0.0, f32::from(u16::MAX)) as usize
    }
}

impl FlowPass {
    fn record(
        tree: &LayoutSession<'_>,
        index: usize,
        output: &LayoutOutput,
        deferred: bool,
        inputs: &LayoutInput,
    ) -> Self {
        let locations = if deferred
            && inputs.run_mode == RunMode::PerformLayout
            && !output.oof_candidates.is_empty()
        {
            flow_children(tree, index)
                .into_iter()
                .filter(|&child| is_rendered_element(tree, child))
                .map(|child| {
                    let layout = tree.nodes[child].layout;
                    (child, (layout.location, layout.size))
                })
                .collect()
        } else {
            HashMap::new()
        };
        Self {
            deferred,
            height: output.size.height,
            locations,
            columns: None,
            leading_shift: 0.0,
        }
    }

    /// Place the out-of-flow boxes against the container as the columns left
    /// it. The insets of a box whose containing block the container is
    /// resolve against its final height (CSS 2, 10.1), and a static position
    /// goes where the columns put the content before it (CSS Multi-column 1,
    /// 8.1 lays the content out in columns before the positioned boxes).
    fn finish(
        &self,
        tree: &mut LayoutSession<'_>,
        node_id: NodeId,
        inputs: &LayoutInput,
        mut output: LayoutOutput,
    ) -> LayoutOutput {
        let grown = output.size.height - self.height;
        if let Some(area) = output.oof_positioning_area.as_mut() {
            area.size.height = (area.size.height + grown).max(0.0);
        }
        let index = usize::from(node_id);
        // The columns placed the children only if they moved one, made it
        // narrower or broke it; a strategy that gives up leaves them where
        // they were.
        let placed = |columns: ColumnBox| {
            self.locations.iter().any(|(&id, &(location, size))| {
                let after = tree.nodes[id].layout;
                after.location != location
                    || after.size.width != size.width
                    || column_pieces(tree, index, columns, id).len() > 1
            })
        };
        if let Some(columns) = self
            .columns
            .filter(|&columns| self.deferred && placed(columns))
        {
            let children = tree.children_through_contents(index);
            let on_lines = static_positions_on_column_lines(tree, &children);
            let moves: Vec<Option<StaticMove>> = output
                .oof_candidates
                .iter()
                .map(|candidate| {
                    self.move_of(
                        tree,
                        index,
                        &children,
                        columns,
                        usize::from(candidate.node),
                        candidate.static_position.y.area.start,
                    )
                })
                .collect();
            let mut moves = moves.into_iter();
            // Where an inline-level box goes on its line: the share of the
            // line before its aligned point.
            let share = {
                let node = &tree.nodes[index];
                let direction = if columns.context.rtl {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                };
                crate::layout::dispatch::block_flow::static_inline_share(
                    node.static_position_text_align,
                    direction,
                )
            };
            // A box in an anonymous block of inline content is on a last
            // line, which `text-align-last` aligns.
            let shares = crate::layout::dispatch::block_flow::static_inline_shares(tree, node_id);
            output.oof_candidates.for_each_mut(|candidate| {
                // A box on the lines of a paragraph goes where the columns
                // put its line.
                if let Some(&position) = on_lines.get(&candidate.node) {
                    moves.next();
                    candidate.static_position = position;
                    return;
                }
                // A candidate with no move keeps its place.
                let same = Line {
                    start: 0.0,
                    end: 1.0,
                };
                let moved = moves.next().flatten().unwrap_or(StaticMove {
                    shift: 0.0,
                    line: same,
                    column: same,
                });
                let (x, y) = (
                    &mut candidate.static_position.x,
                    &mut candidate.static_position.y,
                );
                let (line, column) = (moved.line, moved.column);
                let share = shares
                    .iter()
                    .find(|&&(child, _)| child == candidate.node)
                    .map_or(share, |&(_, share)| share);
                x.area = if x.area.start == x.area.end {
                    // The aligned point on the line: it keeps its share of the
                    // line, which narrows to the width of the column.
                    let at = x.area.start
                        + (column.start - line.start)
                        + ((column.end - column.start) - (line.end - line.start)) * share;
                    Line { start: at, end: at }
                } else {
                    // The same area in the column as across the line.
                    let scale =
                        (column.end - column.start) / (line.end - line.start).max(f32::EPSILON);
                    let map = |at: f32| column.start + (at - line.start) * scale;
                    Line {
                        start: map(x.area.start),
                        end: map(x.area.end),
                    }
                };
                y.area.start += moved.shift;
                y.area.end += moved.shift;
            });
        }
        if self.deferred {
            crate::layout::dispatch::finish_block_local_oof(tree, node_id, inputs, &mut output);
        }
        output
    }

    /// How the columns moved the static position of `node`, at `static_y` in
    /// the pass. It follows the content before it in the container: it is
    /// as far past the end of the box before it as in the pass, which puts it
    /// in a later column once it is past the end of that box's column (or
    /// the end of its last piece when the columns broke it), and
    /// the column takes the place of the line across the container that it
    /// was on. After a spanner it stays below the spanner, across the whole
    /// width, and with nothing before it, it starts the first column.
    #[allow(clippy::too_many_arguments)]
    fn move_of(
        &self,
        tree: &LayoutSession<'_>,
        container: usize,
        children: &[usize],
        columns: ColumnBox,
        node: usize,
        static_y: f32,
    ) -> Option<StaticMove> {
        // Only the container's own boxes leave the columns.
        let position = children.iter().position(|&child| child == node)?;
        let previous = children[..position]
            .iter()
            .rev()
            .copied()
            .find(|child| self.locations.contains_key(child));
        // Content after a spanner starts a new row of columns below it.
        let after_spanner = previous.is_some_and(|id| spanning::is_spanner(tree, id));
        let (column, y) = match previous {
            Some(previous) => {
                // The box may be taller in a column than across the
                // container, as its lines are shorter there.
                let (before, size) = self.locations[&previous];
                let layout = tree.nodes[previous].layout;
                let start = layout.location.x - layout.margin.left - columns.origin.x;
                // A relative offset moves the box but not the boxes after it.
                let (_, offset) = crate::layout::used_relative_offset_for_layout(
                    tree.document,
                    tree.style_views.cascade(),
                    previous,
                );
                let past_end = static_y - (before.y - offset + size.height);
                // A paragraph whose lines go on in later columns ends in the
                // column of its last lines.
                match paragraph_end(tree, previous) {
                    Some((index, end)) => (
                        index,
                        layout.location.y
                            + end
                            + layout.padding.bottom
                            + layout.border.bottom
                            + past_end
                            - columns.origin.y,
                    ),
                    None => match column_pieces(tree, container, columns, previous)[..] {
                        // A box that the columns broke ends with its last
                        // piece, which may be shorter than the columns.
                        [_, .., (column, bottom)] => (column, bottom + past_end - columns.origin.y),
                        _ => (
                            if after_spanner {
                                0
                            } else {
                                columns.index_at(start)
                            },
                            layout.location.y + layout.size.height + past_end - columns.origin.y,
                        ),
                    },
                }
            }
            None => (0, static_y + self.leading_shift - columns.origin.y),
        };
        Some(static_move_to(columns, column, y, static_y))
    }
}

/// Whether `child` is a paragraph with an out-of-flow box on its lines.
fn holds_out_of_flow_lines(tree: &Document, child: usize) -> bool {
    tree.nodes[child].ifc.as_ref().is_some_and(|root| {
        root.boxes
            .iter()
            .any(|box_| box_.kind == crate::layout::ifc::boxes::IfcBoxKind::OutOfFlow)
    })
}

/// The static positions of the out-of-flow boxes on the lines of the
/// paragraphs among `children` that the columns broke, in the container: each
/// goes with the line it sits on to the column of that line.
fn static_positions_on_column_lines(
    tree: &mut LayoutSession<'_>,
    children: &[usize],
) -> HashMap<NodeId, Point<crate::layout::protocol::AxisStaticPosition>> {
    let mut positions = HashMap::new();
    for &child in children {
        let paragraphs: Vec<_> = paragraphs_with_out_of_flow_lines(tree, child)
            .into_iter()
            .filter(|&(paragraph, _)| {
                tree.nodes[paragraph]
                    .ifc
                    .as_ref()
                    .is_some_and(|root| root.multicol_fragments.is_some())
            })
            .collect();
        for (paragraph, offset) in paragraphs {
            let size = tree.nodes[paragraph].layout.size;
            let mut output = LayoutOutput::HIDDEN;
            crate::layout::ifc::boxes::place_out_of_flow(tree, paragraph, size, &mut output);
            output.oof_candidates.translate(offset);
            for candidate in output.oof_candidates.iter() {
                positions.insert(candidate.node, candidate.static_position);
            }
        }
    }
    positions
}

/// The paragraphs with an out-of-flow box on their lines that `child` is or
/// holds inside plain blocks (see [`passes_lines_through`]), each with the
/// offset of its box from the box that holds `child`.
fn paragraphs_with_out_of_flow_lines(tree: &Document, child: usize) -> Vec<(usize, Point<f32>)> {
    let mut found = Vec::new();
    let mut pending = vec![(child, Point::ZERO)];
    while let Some((id, offset)) = pending.pop() {
        let location = tree.nodes[id].layout.location;
        let offset = Point {
            x: offset.x + location.x,
            y: offset.y + location.y,
        };
        if holds_out_of_flow_lines(tree, id) {
            found.push((id, offset));
        } else if passes_lines_through(tree, id) {
            pending.extend(
                tree.children_through_contents(id)
                    .into_iter()
                    .map(|inner| (inner, offset)),
            );
        }
    }
    found
}

/// Whether `id` is a plain block of the flow of the columns, which the
/// column strategies break along with the paragraphs inside it: a block box
/// with no lines and no columns of its own, which is not the containing block
/// of the positioned boxes inside it.
fn passes_lines_through(tree: &Document, id: usize) -> bool {
    let node = &tree.nodes[id];
    node.kind() == NodeKind::Element
        && node.ifc.is_none()
        && !node.is_multicol_container()
        && node.formatting_context == FormattingContext::Block
        && node.position() == &PositionValue::Static
        && !node.claims_absolute_oof
        && !node.claims_fixed_oof
}

/// The pieces the columns made of the box `id`, in order, each as its column
/// and the bottom of its border box in the container: the fragment records
/// that the latest layout of `container` placed under its own record.
fn column_pieces(
    tree: &LayoutSession<'_>,
    container: usize,
    columns: ColumnBox,
    id: usize,
) -> Vec<(usize, f32)> {
    let records = &tree.fragment_tree;
    let live = |index: usize| (!records.is_retired(index)).then(|| &records.fragments[index]);
    let mut pieces: Vec<(usize, f32)> = records
        .records_of(id)
        .iter()
        .filter_map(|&index| {
            let record = live(index)?;
            live(record.parent?).filter(|parent| parent.node_id == container)?;
            let column = record
                .fragmentainer
                .checked_sub(columns.context.column_index)?;
            Some((column, record.rect.y + record.rect.height))
        })
        .collect();
    pieces.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pieces
}

/// The move that puts a static position at `y` below the top of `column`.
fn static_move_to(columns: ColumnBox, column: usize, y: f32, static_y: f32) -> StaticMove {
    let line = Line {
        start: columns.origin.x,
        end: columns.origin.x + columns.context.available_width,
    };
    let column_start = columns.origin.x + columns.context.column_offset_x(column);
    StaticMove {
        shift: columns.origin.y + y - static_y,
        line,
        column: Line {
            start: column_start,
            end: column_start + columns.context.column_width,
        },
    }
}

/// The column of the last lines of the paragraph `id` when the columns broke
/// it, with the offset of their end from the top of the box.
fn paragraph_end(tree: &LayoutSession<'_>, id: usize) -> Option<(usize, f32)> {
    let root = tree.nodes[id].ifc.as_ref()?;
    let fragments = root.multicol_fragments.as_ref()?;
    let lines = &root.lines.as_ref()?.lines;
    let last = fragments.last()?;
    let first_line = lines.get(last.line_start)?;
    let end_line = lines.get(last.line_end.checked_sub(1)?)?;
    let end = end_line.block_offset() + end_line.block_size() - first_line.block_offset();
    Some((last.fragmentainer, last.y + end))
}

/// Whether `id` is an element that generates a box.
fn is_rendered_element(tree: &Document, id: usize) -> bool {
    let node = &tree.nodes[id];
    node.is_in_document() && node.kind() == NodeKind::Element && !node.is_display_none()
}

/// How the columns moved the static position of an out-of-flow box.
struct StaticMove {
    /// The offset to add to it in the block axis.
    shift: f32,
    /// The inline extent of the line across the container that it was on.
    line: Line<f32>,
    /// The inline extent of the column it is in now.
    column: Line<f32>,
}

/// Space children with a logical minimum block size that avoid breaks
/// inside across the definite `available_height` of the container `index`,
/// and keep an auto `height` at the tallest such child. The foundational
/// block path cannot break between them, so this approximates the columns.
fn space_min_constrained_children(
    tree: &mut LayoutSession<'_>,
    index: usize,
    available_height: Option<f32>,
    height_definite: bool,
    height: &mut f32,
) {
    if let Some(parent_height) = available_height.filter(|_| {
        multicol_has_min_constrained_child(tree, index)
            && !multicol_has_direct_break_flow(tree, index)
    }) {
        let children: Vec<usize> = flow_children(tree, index)
            .into_iter()
            .filter(|&child| {
                tree.nodes[child].is_in_document()
                    && tree.nodes[child].kind() == NodeKind::Element
                    && !tree.nodes[child].is_display_none()
            })
            .collect();
        // The minimum-sized child makes the list non-empty.
        let child_height = children
            .first()
            .map_or(0.0, |&first| tree.nodes[first].layout.size.height);
        // `break-inside: avoid` consumes the unfragmented overflow on both
        // sides of a too-short/too-tall fragmentainer. Taffy does not
        // expose that fragmentation marker on its foundational block
        // path, so express the equivalent separation as a direct-child
        // block offset.
        let step = child_height + 2.0 * (parent_height - child_height).abs();
        for (order, child) in children.into_iter().enumerate() {
            tree.nodes[child].layout.location.y = order as f32 * step;
            tree.nodes[child].needs_relative_block_paint_offset = true;
        }
    }
    if !height_definite && multicol_has_min_constrained_child(tree, index) {
        // The minimum-sized children overflow the auto multicol box, but the
        // auto box's used block-size remains the minimum child size rather
        // than the sum of those overflowing children.
        let min_child_height = flow_children(tree, index)
            .into_iter()
            .filter(|&child| {
                tree.nodes[child].is_in_document()
                    && tree.nodes[child].kind() == NodeKind::Element
                    && !tree.nodes[child].is_display_none()
            })
            .map(|child| tree.nodes[child].layout.size.height)
            .fold(0.0_f32, f32::max);
        *height = height.min(min_child_height);
    }
}

/// How the parent of an in-flow multicol container sizes its block axis.
#[derive(Clone, Copy)]
enum FlowPlacement {
    /// A row flex line or a grid area; `true` when the item stretches to it.
    Stretched(bool),
    /// A column flex container; `flexed` when the item grows or has a
    /// non-auto flex basis.
    ColumnFlex { flexed: bool },
}

/// The content height that the maximum height of `node_id` leaves its
/// columns, no more than the content height of its border box of
/// `border_box_height` with `within_border_box`.
fn multicol_max_fragmentainer_height(
    tree: &LayoutSession<'_>,
    node_id: usize,
    border_box_height: f32,
    within_border_box: bool,
    parent_height: Option<f32>,
    parent_width: Option<f32>,
) -> Option<f32> {
    let style = style_of(tree, node_id);
    let max_size: Dimension = style.max_size().height.into();
    // A percentage of an indefinite height leaves the height unbounded (CSS
    // Sizing 3 §5.2.1), where it would bound the columns at no height.
    if parent_height.is_none() && !matches!(max_size.expand(), ExpandedDimension::Length(_)) {
        return None;
    }
    let max_height = multicol_definite_dimension(tree, max_size, parent_height)?;
    let basis = parent_width.unwrap_or(border_box_height).max(0.0);
    let (padding, border) = (style.padding(), style.border());
    let insets = multicol_resolve_inset(tree, padding.top, basis)
        + multicol_resolve_inset(tree, padding.bottom, basis)
        + multicol_resolve_inset(tree, border.top, basis)
        + multicol_resolve_inset(tree, border.bottom, basis);
    let max_content_height = if style.box_sizing() == BoxSizing::BorderBox {
        (max_height - insets).max(0.0)
    } else {
        max_height
    };
    if !within_border_box {
        return Some(max_content_height);
    }
    let used_content_height = (border_box_height - insets).max(0.0);
    Some(used_content_height.min(max_content_height))
}

/// The input that lays a child out in a column of `column_width`, at
/// `known_width` when the column fixes its width; its height comes from its
/// content within `available_height`.
fn column_child_input(
    known_width: Option<f32>,
    column_width: f32,
    parent_height: Option<f32>,
    available_height: AvailableSpace,
) -> LayoutInput {
    LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: known_width,
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(column_width),
            height: parent_height,
        },
        available_space: Size {
            width: AvailableSpace::Definite(column_width),
            height: available_height,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    }
}

/// `input` for `child` of the column container `parent`, whose block-end
/// margin collapses with the block-end margins of its last children when
/// [`end_margin_escapes`] (CSS 2, 8.3.1): the column holds them below the
/// child, where the end of the column truncates them, not the child.
fn collapsing_through(
    tree: &LayoutSession<'_>,
    parent: usize,
    child: usize,
    input: LayoutInput,
) -> LayoutInput {
    if !end_margin_escapes(tree, parent, child) {
        return input;
    }
    LayoutInput {
        vertical_margins_are_collapsible: Line {
            start: false,
            end: true,
        },
        ..input
    }
}

/// Whether a block-end margin inside `child` of the column container
/// `parent` adjoins the block end of `child` (CSS 2, 8.3.1): `child` and the
/// last boxes in flow inside it, down to one with such a margin, are blocks
/// of the same formatting context with nothing at their block ends that
/// separates the margins.
fn end_margin_escapes(tree: &LayoutSession<'_>, parent: usize, child: usize) -> bool {
    let zero_margin = LengthPercentageAuto::length(0.0);
    let (mut parent, mut current) = (parent, child);
    loop {
        let node = layout_node(tree, current);
        let style = style_of(tree, current);
        if !flows_beside_column_floats(tree, parent, current)
            || node.ifc.is_some()
            || !style.size().height.is_auto()
            || style.padding().bottom != LengthPercentage::ZERO
            || style.border().bottom != LengthPercentage::ZERO
        {
            return false;
        }
        let Some(last) = flow_children(tree, current)
            .into_iter()
            .rev()
            .find(|&child| {
                tree.nodes[child].is_in_document()
                    && tree.nodes[child].kind() == NodeKind::Element
                    && !tree.nodes[child].is_display_none()
                    && tree.nodes[child].layout_position() != Position::Absolute
                    && !is_floated(tree, child)
            })
        else {
            return false;
        };
        if style_of(tree, last).margin().bottom != zero_margin {
            return true;
        }
        (parent, current) = (current, last);
    }
}

/// Lay `child` of the column container `parent` out with `input` as
/// [`collapsing_through`] lays it out, and give its output with its
/// block-start and block-end margins: the block-end margin collapsed with
/// the ones inside it that adjoin its end.
fn lay_out_column_child(
    tree: &mut LayoutSession<'_>,
    parent: usize,
    child: usize,
    input: LayoutInput,
    column_width: f32,
) -> (LayoutOutput, BoxLayout, f32, f32) {
    let input = collapsing_through(tree, parent, child, input);
    let output = tree.compute_child_layout(NodeId::from(child), input);
    let layout = column_child_layout(tree, child, column_width);
    let bottom = output
        .bottom_margin
        .collapse_with_margin(layout.margin.bottom)
        .resolve();
    (output, layout, layout.margin.top, bottom)
}

/// The left and right margins of a box that are not auto, with percentages
/// and `calc()` resolved against the column width.
fn column_definite_margins(
    style: &LayoutStyleView<'_>,
    column_width: f32,
) -> (Option<f32>, Option<f32>) {
    let margin = style.margin();
    let resolve = |value: LengthPercentageAuto| value.maybe_resolve(Some(column_width));
    (resolve(margin.left), resolve(margin.right))
}

/// The layout block flow stored for `child`, with the padding and the margins
/// above and below it that depend on a percentage basis resolved against the
/// column of `column_width` that it is measured in. Block flow resolved them
/// against the whole container, but the column is the containing block of a
/// box in it.
fn column_child_layout(tree: &LayoutSession<'_>, child: usize, column_width: f32) -> BoxLayout {
    let mut layout = tree.nodes[child].layout;
    if layout_node(tree, child).kind() != NodeKind::Element {
        return layout;
    }
    let style = style_of(tree, child);
    let padding = style.padding();
    let depends_on_basis = |value: LengthPercentage| {
        value.is_calc() || value.resolve_or_zero(Some(0.0)) != value.resolve_or_zero(Some(1.0))
    };
    if [padding.top, padding.right, padding.bottom, padding.left]
        .into_iter()
        .any(depends_on_basis)
    {
        layout.padding = padding.resolve_or_zero(Some(column_width));
    }
    let margin = style.margin();
    let resolved = |value: LengthPercentageAuto, used: f32| {
        if value.is_calc() || value.resolve(Some(0.0)) != value.resolve(Some(1.0)) {
            value.maybe_resolve(Some(column_width)).unwrap_or(0.0)
        } else {
            used
        }
    };
    layout.margin.top = resolved(margin.top, layout.margin.top);
    layout.margin.bottom = resolved(margin.bottom, layout.margin.bottom);
    layout
}

/// The room between the horizontal margins of a box in a column of
/// `column_width`, where an auto margin counts as zero.
fn column_room(style: &LayoutStyleView<'_>, column_width: f32) -> f32 {
    let (left, right) = column_definite_margins(style, column_width);
    (column_width - left.unwrap_or(0.0) - right.unwrap_or(0.0)).max(0.0)
}

/// The left and right margins of a box when its border box is `child_width`
/// wide in a column of `column_width`. Auto margins share the room the width
/// and the other margin leave (CSS 2, 10.3.3), except on a float, where they
/// are zero.
fn column_horizontal_margins(
    style: &LayoutStyleView<'_>,
    column_width: f32,
    child_width: f32,
) -> (f32, f32) {
    let (left, right) = column_definite_margins(style, column_width);
    let free = if style.float().is_floated() {
        0.0
    } else {
        (column_width - child_width - left.unwrap_or(0.0) - right.unwrap_or(0.0)).max(0.0)
    };
    match (left, right) {
        (Some(left), Some(right)) => (left, right),
        (Some(left), None) => (left, free),
        (None, Some(right)) => (free, right),
        (None, None) => (free / 2.0, free / 2.0),
    }
}

/// The input that lays `child` out in a column of `column_width`: at the
/// width the column imposes on it, if any, and for a float or a button with an
/// auto width within the room its margins leave. A block that `justify-self`
/// places at a position takes its fit-content width in that room instead
/// (CSS Box Alignment 3 §6.1).
fn column_child_layout_input(
    tree: &mut LayoutSession<'_>,
    child: usize,
    column_width: f32,
    parent_height: Option<f32>,
    available_height: AvailableSpace,
) -> LayoutInput {
    if layout_node(tree, child).kind() != NodeKind::Element {
        return column_child_input(
            Some(column_width),
            column_width,
            parent_height,
            available_height,
        );
    }
    // An authored width resolves against the column width instead, and a
    // float or a button with an auto width shrinks to fit its content within
    // the column (HTML Standard 15.5.3 for the button).
    let (room, shrinks, auto_width) = {
        let style = style_of(tree, child);
        (
            column_room(&style, column_width),
            style.float().is_floated() || layout_node(tree, child).fits_content_when_block_level(),
            style.size().width == Dimension::auto(),
        )
    };
    let imposed_width = (auto_width && !shrinks).then(|| {
        if crate::layout::dispatch::block_flow::justify_fits_content(tree, child) {
            column_fit_content_width(tree, child, column_width, parent_height, room)
        } else {
            room
        }
    });
    let mut input =
        column_child_input(imposed_width, column_width, parent_height, available_height);
    if input.known_dimensions.width.is_none() && shrinks {
        input.available_space.width = AvailableSpace::Definite(room);
    }
    input
}

/// The fit-content width of `child` in the `room` of a column of
/// `column_width`: its max-content width, but no wider than the room unless
/// its min-content width is.
pub(super) fn column_fit_content_width(
    tree: &mut LayoutSession<'_>,
    child: usize,
    column_width: f32,
    parent_height: Option<f32>,
    room: f32,
) -> f32 {
    let mut measure = |space| {
        let mut input = column_child_input(
            None,
            column_width,
            parent_height,
            AvailableSpace::MaxContent,
        );
        input.run_mode = RunMode::ComputeSize;
        input.known_dimensions_are_definite.width = false;
        input.available_space.width = space;
        tree.compute_child_layout(NodeId::from(child), input)
            .size
            .width
    };
    let max_content = measure(AvailableSpace::MaxContent);
    let min_content = measure(AvailableSpace::MinContent);
    max_content.min(room).max(min_content)
}

pub(crate) fn multicol_definite_dimension(
    _tree: &Document,
    value: Dimension,
    basis: Option<f32>,
) -> Option<f32> {
    let basis = basis.unwrap_or(0.0);
    let resolved = match value.expand() {
        ExpandedDimension::Length(px) => px,
        ExpandedDimension::Percent(percent) => basis * percent,
        ExpandedDimension::Calc(pointer) => pointer.resolve(basis),
        ExpandedDimension::Auto
        | ExpandedDimension::MinContent
        | ExpandedDimension::MaxContent
        | ExpandedDimension::FitContentPx(_)
        | ExpandedDimension::FitContentPercent(_)
        | ExpandedDimension::FitContentCalc(_)
        | ExpandedDimension::FitContent
        | ExpandedDimension::Stretch
        | ExpandedDimension::Content => return None,
    };
    resolved.is_finite().then_some(resolved.max(0.0))
}

// cov:ignore: nested recursive layout is exercised by the ignored nested WPT reftests.
fn multicol_resolve_inset(_tree: &Document, value: LengthPercentage, basis: f32) -> f32 {
    let resolved = match value.expand() {
        ExpandedLengthPercentage::Length(px) => px,
        ExpandedLengthPercentage::Percent(percent) => basis * percent,
        ExpandedLengthPercentage::Calc(pointer) => pointer.resolve(basis),
    };
    if resolved.is_finite() {
        resolved.max(0.0)
    } else {
        0.0
    }
}

// cov:ignore: nested recursive layout is exercised by the ignored nested WPT reftests.
fn multicol_content_width(
    tree: &LayoutSession<'_>,
    node_id: usize,
    border_box_width: f32,
    parent_width: Option<f32>,
) -> f32 {
    let style = style_of(tree, node_id);
    let (padding, border) = (style.padding(), style.border());
    let basis = parent_width.unwrap_or(border_box_width).max(0.0);
    let horizontal = multicol_resolve_inset(tree, padding.left, basis)
        + multicol_resolve_inset(tree, padding.right, basis)
        + multicol_resolve_inset(tree, border.left, basis)
        + multicol_resolve_inset(tree, border.right, basis);
    (border_box_width - horizontal).max(0.0)
}

fn multicol_authored_content_height(
    tree: &LayoutSession<'_>,
    node_id: usize,
    height: f32,
    parent_width: Option<f32>,
    fallback_width: f32,
) -> f32 {
    let style = style_of(tree, node_id);
    if style.box_sizing() != TaffyBoxSizing::BorderBox {
        return height;
    }
    // A fragmentainer's height measures content, while a border-box authored
    // height includes block-axis padding and borders.
    let basis = parent_width.unwrap_or(fallback_width).max(0.0);
    let (padding, border) = (style.padding(), style.border());
    let insets = multicol_resolve_inset(tree, padding.top, basis)
        + multicol_resolve_inset(tree, padding.bottom, basis)
        + multicol_resolve_inset(tree, border.top, basis)
        + multicol_resolve_inset(tree, border.bottom, basis);
    (height - insets).max(0.0)
}

// cov:ignore: nested recursive layout is exercised by the ignored nested WPT reftests.
fn multicol_has_nested_descendant(tree: &Document, node_id: usize) -> bool {
    let mut pending = tree.nodes[node_id].children.clone();
    while let Some(child) = pending.pop() {
        if tree.nodes[child].is_multicol_container() {
            return true;
        }
        pending.extend(tree.nodes[child].children.iter().copied());
    }
    false
}

// cov:ignore: nested recursive layout is exercised by the ignored nested WPT reftests.
fn multicol_has_direct_break_flow(tree: &Document, node_id: usize) -> bool {
    flow_children(tree, node_id).into_iter().any(|child| {
        tree.nodes[child].kind() == NodeKind::Element
            && tree.nodes[child].is_in_document()
            && tree.nodes[child]
                .children
                .iter()
                .any(|&grandchild| tree.nodes[grandchild].tag_name() == Some("br"))
    })
}

/// Whether `subtree_root` or a rendered descendant is a float or has a
/// block-direction margin, which adjoins and collapses with the margin of a
/// sibling on the block layout but not on the column strategies.
fn multicol_subtree_has_float_or_block_margin(
    tree: &LayoutSession<'_>,
    subtree_root: usize,
) -> bool {
    let zero = LengthPercentageAuto::length(0.0);
    let mut pending = vec![subtree_root];
    while let Some(node_id) = pending.pop() {
        let node = layout_node(tree, node_id);
        if !node.is_in_document() || node.is_display_none() {
            continue;
        }
        let style = style_of(tree, node_id);
        let margin = style.margin();
        if style.float().is_floated() || margin.top != zero || margin.bottom != zero {
            return true;
        }
        pending.extend(node.children.iter().copied());
    }
    false
}

/// Whether `node_id` holds an absolutely positioned (or fixed) box that the
/// column strategies cannot leave out: any such box that is not one of its
/// own that leave the columns (see [`leaves_the_columns`]). A box inside one
/// in flow breaks across the columns with it, or sits on the lines of a
/// paragraph that the columns may move, so the container keeps it in its
/// flow and the full-width path.
fn multicol_has_out_of_flow_descendant(tree: &Document, node_id: usize) -> bool {
    let mut pending = tree.nodes[node_id].children.clone();
    while let Some(child) = pending.pop() {
        let node = &tree.nodes[child];
        let own = tree.taffy_parent_of(child) == Some(node_id) && leaves_the_columns(tree, child);
        if node.layout_position() == Position::Absolute
            && !own
            && !sits_on_column_lines(tree, node_id, child)
        {
            return true;
        }
        pending.extend_from_slice(&node.children);
    }
    false
}

/// Whether the out-of-flow box `node` sits on the lines of the container
/// `container` or of one of its children in flow: a box of that paragraph,
/// which the columns move with the line it is on.
fn sits_on_column_lines(tree: &Document, container: usize, node: usize) -> bool {
    // The paragraph of the box, when the columns split its lines with the
    // boxes on them.
    let Some(root) = tree
        .ancestors(node)
        .find(|&id| {
            tree.nodes[id].ifc.as_ref().is_some_and(|root| {
                root.boxes.iter().any(|box_| {
                    box_.node == node
                        && box_.kind == crate::layout::ifc::boxes::IfcBoxKind::OutOfFlow
                })
            })
        })
        .filter(|&root| {
            !tree.nodes[root].column_span_all
                && tree.nodes[root].ifc.as_ref().is_some_and(|root| {
                    root.holds_only_line_boxes()
                        && root.writing_mode == shodo::geometry::WritingMode::HorizontalTb
                })
        })
    else {
        return false;
    };
    let mut current = root;
    while current != container {
        match tree.taffy_parent_of(current) {
            Some(parent) if parent == container || passes_lines_through(tree, parent) => {
                current = parent;
            }
            _ => return false,
        }
    }
    true
}

/// Whether `id` is an absolutely positioned (or fixed) element that a
/// multicol container lays out itself: a child of the container, outside its
/// lines, whose containing block is therefore the container or a box outside
/// it. Such a box is laid out against its containing block, outside the
/// fragmentation context of the columns, so the columns neither hold nor
/// break it (CSS Multi-column 1, 8.1: "the multi-column container is the
/// containing block"; CSS Fragmentation 3, 4.1). It is left out of the flow
/// the column strategies lay out, with its own position.
pub(super) fn leaves_the_columns(tree: &Document, id: usize) -> bool {
    let node = &tree.nodes[id];
    node.kind() == NodeKind::Element
        && node.layout_position() == Position::Absolute
        && tree.taffy_parent_of(id).is_some_and(|parent| {
            let container = &tree.nodes[parent];
            container.is_multicol_container()
                && container.formatting_context != FormattingContext::Inline
        })
}

/// The children of `parent` that take part in the flow of the columns: those
/// of [`Document::children_through_contents`] less the boxes that leave the
/// columns (see [`leaves_the_columns`]).
pub(super) fn flow_children(tree: &Document, parent: usize) -> Vec<usize> {
    let mut children = tree.children_through_contents(parent);
    children.retain(|&child| !leaves_the_columns(tree, child));
    children
}

// cov:ignore: direct block fragmentation is exercised by the ignored multicol WPT reftests.
fn multicol_has_direct_block_child(tree: &Document, node_id: usize) -> bool {
    flow_children(tree, node_id).into_iter().any(|child| {
        tree.nodes[child].is_in_document()
            && tree.nodes[child].kind() == NodeKind::Element
            && !tree.nodes[child].is_display_none()
    })
}

// Whether `node_id` has several child boxes, or one with block-edge padding
// or border, and every one is an in-flow block of lines whose height comes from
// its content and whose block edges, if any, its pieces slice, which the custom
// path breaks between lines in a definite-height container as well. A box with
// nothing inside it may stand among them, if one of the others holds lines: one
// with a block size of its own, which the planner slices at column ends, or
// one with no room of its own, whose margins collapse through it. So may a box
// of lines with a height of its own (see `is_sized_paragraph`), and a box that
// makes a formatting context of its own (see `is_whole_formatting_context_box`),
// which the planner places whole when it holds one row of lines. A `flow-root`
// box of lines counts as a paragraph.
//
// One undecorated paragraph also counts when `balances` is set: the columns of
// a definite-height container that balance take their height from the planner,
// which the lines of a single paragraph need as well.
fn multicol_has_only_paragraph_children(
    tree: &LayoutSession<'_>,
    node_id: usize,
    balances: bool,
) -> bool {
    let mut children = flow_children(tree, node_id).into_iter().filter(|&child| {
        tree.nodes[child].is_in_document()
            && tree.nodes[child].kind() == NodeKind::Element
            && !tree.nodes[child].is_display_none()
    });
    // One undecorated paragraph already breaks between its lines on the
    // existing path.
    let several = children.clone().nth(1).is_some();
    let mut decorated = false;
    let mut sized_lines = false;
    let mut paragraphs = 0usize;
    let plain = children.all(|child| {
        if lineless::is_sized_leaf(tree, child) || lineless::is_margin_only_block(tree, child) {
            return insets_are_a_relative_offset(tree, child);
        }
        // A wrapper whose paragraphs join the flow of the columns counts as
        // the paragraphs it holds. A chain of wrappers around one paragraph
        // that is the container's only box keeps the strategies of such
        // chains; beside other boxes, nothing else breaks it between columns.
        if let Some(count) =
            paragraph_group::wrapped_paragraphs(tree, child).filter(|&count| count > 1 || several)
        {
            paragraphs += count;
            return true;
        }
        // A box of lines with a height of its own is sliced at column ends,
        // or goes whole to a column, so it needs the planner as a box of lines
        // does. So does a box that
        // makes a formatting context of its own.
        if is_sized_paragraph(tree, child)
            || is_whole_formatting_context_box(tree, child)
            || is_whole_button(tree, child)
        {
            // The planner also breaks a box of lines with a height of its own
            // between its lines, which the path of one paragraph does not.
            sized_lines |= is_sized_paragraph(tree, child)
                && tree.nodes[child].layout_position() == Position::Static;
            paragraphs += 1;
            return insets_are_a_relative_offset(tree, child);
        }
        let node = &tree.nodes[child];
        let style = style_of(tree, child);
        let margin = style.margin();
        let block_edges = lineless::has_block_edge_decorations(&style);
        // A paragraph that stands alone with padding or border at its sides
        // also needs the planner: the path it would take otherwise lays it
        // out at the width of the container.
        decorated |= block_edges
            || (lineless::has_inline_edge_decorations(&style) && cuts_block_edges(node));
        // So does one with floats on its lines, which the planner sends with
        // those lines to their columns.
        decorated |= line_floats(tree, child).is_some_and(|floats| !floats.is_empty());
        paragraphs += 1;
        // Block-edge decoration needs slice or clone geometry for each piece,
        // which the stream gives the lines it places; the planner collapses the adjoining
        // margins as numbers, which `auto` would leave to the layout of the box
        // (a percentage is a share of the column width, which
        // `column_child_layout` resolves before the planner reads it); and the
        // line offsets are read as horizontal block offsets.
        node.formatting_context == FormattingContext::Inline
            && !node
                .authored_writing_mode
                .is_some_and(WritingMode::is_vertical)
            && matches!(node.display(), DisplayValue::Block | DisplayValue::FlowRoot)
            && (!block_edges || cuts_block_edges(node))
            && !margin.top.is_auto()
            && !margin.bottom.is_auto()
            && node.layout_position() != Position::Absolute
            && insets_are_a_relative_offset(tree, child)
            && !style.float().is_floated()
            && style.size().height.is_auto()
            && style.min_size().height.is_auto()
            && style.max_size().height.is_auto()
    });
    // The paragraphs of a wrapper count as the container's own.
    plain && paragraphs > 0 && (several || paragraphs > 1 || decorated || sized_lines || balances)
}

/// Whether the insets of `child` can be left to the painter once the columns
/// place the box: it has none, or it is `position: relative` with only inline
/// insets, whose offset the painter adds to the location the column strategy
/// gives it.
///
/// This is the rule for a box that a strategy derives from the location block
/// flow gave it, as the boxes of a chain of single children are: a block-axis
/// inset is part of that location and moves the box across pages, which
/// pagination measures from it. A box that a strategy places itself takes
/// [`insets_are_a_relative_offset`].
fn insets_are_a_relative_inline_offset(tree: &LayoutSession<'_>, child: usize) -> bool {
    let inset = style_of(tree, child).inset();
    inset.top.is_auto()
        && inset.bottom.is_auto()
        && (inset.left.is_auto() && inset.right.is_auto()
            || tree.nodes[child].layout_position() == Position::Relative)
}

/// Whether the insets of `child`, a box that the columns place themselves, can
/// be left to the painter: it has none, or it is `position: relative`. The
/// painter adds the whole offset to the location the column strategy gives it,
/// and [`leave_block_offset_to_painter`] tells pagination so.
fn insets_are_a_relative_offset(tree: &LayoutSession<'_>, child: usize) -> bool {
    tree.nodes[child].layout_position() == Position::Relative
        || insets_are_a_relative_inline_offset(tree, child)
}

/// Record that the columns placed `child` without the block offset of its
/// `position: relative` insets, which the painter adds. Pagination measures
/// that offset from the location layout gave the box unless it is told so.
/// A box on a line is placed with its offset, so it is left as it is.
fn leave_block_offset_to_painter(tree: &mut LayoutSession<'_>, child: usize) {
    let inset = style_of(tree, child).inset();
    let node = &tree.nodes[child];
    if node.layout_position() == Position::Relative
        && !node.display().is_inline_level()
        && !(inset.top.is_auto() && inset.bottom.is_auto())
    {
        tree.nodes[child].needs_relative_block_paint_offset = true;
    }
}

// A logical non-auto child minimum paired with break avoidance participates
// in block sizing before column projection. Keep that case on the foundational
// path until the custom projection can account for the minimum's unfragmented
// overflow.
fn multicol_has_min_constrained_child(tree: &LayoutSession<'_>, node_id: usize) -> bool {
    flow_children(tree, node_id).into_iter().any(|child| {
        tree.nodes[child].is_in_document()
            && tree.nodes[child].kind() == NodeKind::Element
            && !tree.nodes[child].is_display_none()
            && tree.nodes[child].has_logical_min_block_size
            && !style_of(tree, child).min_size().height.is_auto()
    })
}

#[cfg(test)]
fn can_balance_single_paragraph(tree: &LayoutSession<'_>, child: usize) -> bool {
    can_balance_single_paragraph_shape(tree, child, BlockEdges::Refused)
        && breaks_inside_freely(tree, child)
}

/// Whether `child` is a paragraph of text alone whose lines break between
/// columns, whatever its `break-inside`. With `edges`, it may have block-edge
/// padding and border (see [`can_balance_paragraph_box`]).
fn can_balance_single_paragraph_shape(
    tree: &LayoutSession<'_>,
    child: usize,
    edges: BlockEdges,
) -> bool {
    can_balance_atomic_paragraph_shape(tree, child, edges)
        && tree.nodes[child].ifc_boxes().is_empty()
}

/// Whether `child` is a paragraph whose lines break between columns and whose
/// boxes, if any, are atomic inlines. Those sit on the lines like text, so
/// each goes to the column of its line. With `edges`, the paragraph may have
/// block-edge padding and border (see [`can_balance_paragraph_box`]).
fn can_balance_atomic_paragraph(tree: &LayoutSession<'_>, child: usize, edges: BlockEdges) -> bool {
    can_balance_atomic_paragraph_shape(tree, child, edges) && breaks_inside_freely(tree, child)
}

/// [`can_balance_atomic_paragraph`] whatever the `break-inside` of `child`.
fn can_balance_atomic_paragraph_shape(
    tree: &LayoutSession<'_>,
    child: usize,
    edges: BlockEdges,
) -> bool {
    can_balance_paragraph_shape(tree, child, edges)
        && tree.nodes[child].ifc_writing_mode() == Some(shodo::geometry::WritingMode::HorizontalTb)
        && paragraph_boxes_are_atomic(tree, child)
}

/// Whether the paragraph `node_id` has no box but atomic inlines and
/// out-of-flow boxes, which go with their lines too.
fn paragraph_boxes_are_atomic(tree: &Document, node_id: usize) -> bool {
    use crate::layout::ifc::boxes::IfcBoxKind;
    tree.nodes[node_id].ifc.as_ref().is_some_and(|root| {
        root.boxes
            .iter()
            .all(|box_| matches!(box_.kind, IfcBoxKind::Atomic | IfcBoxKind::OutOfFlow))
    })
}
/// A float of a paragraph that rides its lines: it goes whole to the column of
/// the line it starts on, as an atomic inline does, and the lines beside it
/// keep the room it takes from them.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineFloat {
    /// The float.
    pub(super) node: usize,
    /// The line it starts on.
    pub(super) line: usize,
    /// Where its margin box ends, in the coordinates of the lines.
    pub(super) bottom: f32,
}

/// The floats of the paragraph `id`, each with the line it starts on, when
/// every float inside the paragraph is a float of its own lines that holds no
/// float in turn: a float nested deeper would break between columns on its
/// own terms. `None` when the paragraph holds another float, no lines, or
/// room above its first line.
pub(super) fn line_floats(tree: &LayoutSession<'_>, id: usize) -> Option<Vec<LineFloat>> {
    use crate::layout::ifc::boxes::IfcBoxKind;
    let root = tree.nodes[id].ifc.as_ref()?;
    let lines = root.lines.as_ref()?;
    // A float too wide for its first line pushes the lines below it, which
    // leaves room above the first line that the columns would not place.
    let first = lines.lines.first();
    first
        .is_none_or(|line| line.block_offset() <= LINE_EPSILON)
        .then_some(())?;
    // A float is placed from the border box of the paragraph, and its lines
    // from its content box.
    let own = tree.nodes[id].layout;
    let content_top = own.border.top + own.padding.top;
    let mut floats = Vec::new();
    for box_ in root
        .boxes
        .iter()
        .filter(|box_| box_.kind == IfcBoxKind::Float)
    {
        let float = box_.node;
        let nested = flow_children(tree, float)
            .into_iter()
            .any(|child| multicol_subtree_has_float(tree, child));
        (!nested).then_some(())?;
        let layout = tree.nodes[float].layout;
        // A relatively positioned inline element around the float moves only
        // where it is painted, not the line it belongs to.
        let shift = crate::layout::ifc::boxes::relative_inline_offset_y(tree, id, root, float);
        let top = layout.location.y - shift - layout.margin.top - content_top;
        let line = lines
            .lines
            .iter()
            .rposition(|line| line.block_offset() <= top + LINE_EPSILON)
            .unwrap_or(0);
        floats.push(LineFloat {
            node: float,
            line,
            bottom: layout.location.y - shift + layout.size.height + layout.margin.bottom
                - content_top,
        });
    }
    // Every float inside the paragraph must be one of its lines'.
    let mut count = 0usize;
    let mut pending = flow_children(tree, id);
    while let Some(node) = pending.pop() {
        let hidden = !tree.nodes[node].is_in_document() || tree.nodes[node].is_display_none();
        count += usize::from(!hidden && is_floated(tree, node));
        if !hidden && !is_floated(tree, node) {
            pending.extend(tree.nodes[node].children.iter().copied());
        }
    }
    // A box that grew to contain its floats, as a formatting context root
    // does, is taller than its lines, which the plan alone would place.
    let lines_end = lines
        .lines
        .last()
        .map_or(0.0, |line| line.block_offset() + line.block_size());
    let content = own.size.height - content_top - own.padding.bottom - own.border.bottom;
    (count == floats.len() && (floats.is_empty() || content <= lines_end + LINE_EPSILON))
        .then_some(floats)
}

/// [`can_balance_atomic_paragraph_shape`] for a paragraph whose boxes may
/// also be floats of its lines (see [`line_floats`]).
fn can_balance_paragraph_with_floats(
    tree: &LayoutSession<'_>,
    child: usize,
    edges: BlockEdges,
) -> bool {
    use crate::layout::ifc::boxes::IfcBoxKind;
    can_balance_paragraph_shape(tree, child, edges)
        && tree.nodes[child].ifc_writing_mode() == Some(shodo::geometry::WritingMode::HorizontalTb)
        && tree.nodes[child]
            .ifc
            .as_ref()
            .is_some_and(|root| root.boxes.iter().all(|box_| box_.kind != IfcBoxKind::Block))
}

/// Whether `child` is a block that breaks between its lines at the column
/// edges and whose height follows its content. Block-edge padding and border
/// need slice or clone geometry for each piece, which only a stream that
/// places the pieces with their edges has: with `edges`, the padding and border
/// are accepted when the pieces can carry them (see [`cuts_block_edges`]).
fn can_balance_paragraph_box(tree: &LayoutSession<'_>, child: usize, edges: BlockEdges) -> bool {
    can_balance_paragraph_shape(tree, child, edges) && breaks_inside_freely(tree, child)
}

/// Whether `child` imposes no constraint on the breaks inside it
/// (`break-inside: auto`).
fn breaks_inside_freely(tree: &LayoutSession<'_>, child: usize) -> bool {
    layout_node(tree, child).break_inside == raikiri_style::property::BreakInside::Auto
}

/// [`can_balance_paragraph_box`] whatever the `break-inside` of `child`.
fn can_balance_paragraph_shape(tree: &LayoutSession<'_>, child: usize, edges: BlockEdges) -> bool {
    let node = layout_node(tree, child);
    let layout = node.layout;
    let undecorated = layout.padding.top == 0.0
        && layout.padding.bottom == 0.0
        && layout.border.top == 0.0
        && layout.border.bottom == 0.0;
    (undecorated || edges == BlockEdges::Sliced && cuts_block_edges(node))
        // A button is monolithic: its lines never break between columns.
        && !node.is_html_button()
        && (matches!(node.display(), DisplayValue::Block | DisplayValue::ListItem)
            // A `flow-root` box of lines breaks between them as a paragraph
            // does; an empty one starts a formatting context, so margins do
            // not collapse through it.
            || node.display() == DisplayValue::FlowRoot && node.ifc.is_some())
        && {
            let style = style_of(tree, child);
            style.size().height.is_auto()
                && style.min_size().height.is_auto()
                && style.max_size().height.is_auto()
        }
}

/// Whether `child` is a plain block of lines whose height is authored: a box
/// the planner slices at column ends, whatever its lines would give it, as it
/// slices a box with no lines, keeping its lines in its first piece unless a
/// column end breaks between them, or places
/// whole in a column. The structure decides this before the box
/// is laid out; [`paragraph_group`] also checks that the lines fit the height
/// once they are shaped.
fn is_sized_paragraph(tree: &LayoutSession<'_>, child: usize) -> bool {
    let node = layout_node(tree, child);
    let style = style_of(tree, child);
    node.formatting_context == FormattingContext::Inline
        && (lineless::is_plain_block_holding_lines(tree, child)
            || lineless::is_plain_list_item_holding_lines(tree, child))
        && !node
            .authored_writing_mode
            .is_some_and(WritingMode::is_vertical)
        && node.break_inside == raikiri_style::property::BreakInside::Auto
        && !node.has_before_or_after_content
        && !multicol_subtree_has_float(tree, child)
        && (style_dimension_length(style.size().height).is_some_and(|height| height > 0.0)
            && style.max_size().height.is_auto()
            || clamps_lines_that_break(tree, child))
        && style.min_size().height.is_auto()
        && !style.margin().top.is_auto()
        && !style.margin().bottom.is_auto()
}

/// Whether `child`, a box of lines with no height of its own, is as tall as
/// a positive maximum height lets it be, below the end of its lines, and
/// is one whose lines a column end may break between: it has no block
/// margins, padding or border, stays where the flow puts it, and holds more
/// than one line of text only. Its lines past that height then go on in the
/// next column as those of a box with that height do. One whose lines end
/// above the maximum is an ordinary paragraph.
fn clamps_lines_that_break(tree: &LayoutSession<'_>, child: usize) -> bool {
    let node = layout_node(tree, child);
    let style = style_of(tree, child);
    let Some(maximum) = style_dimension_length(style.max_size().height.into()) else {
        return false;
    };
    let root = node.ifc.as_ref();
    let reach = root.and_then(|root| root.lines.as_ref()).and_then(|lines| {
        (lines.lines.len() > 1)
            .then(|| lines.lines.last())
            .flatten()
            .map(|line| line.block_offset() + line.block_size())
    });
    let zero = LengthPercentageAuto::length(0.0);
    style.size().height.is_auto()
        && maximum > 0.0
        && reach.is_some_and(|reach| reach > tree.nodes[child].layout.size.height + f32::EPSILON)
        && root.is_some_and(|root| root.boxes.is_empty())
        && node.layout_position() == Position::Static
        && style.margin().top == zero
        && style.margin().bottom == zero
        && !lineless::has_block_edge_decorations(&style)
}

/// Whether `child` is an in-flow block-level box that makes a formatting
/// context of its own (a flex, grid or table box, or a `flow-root` box that
/// holds blocks rather than lines) and that the paragraph planner may place
/// whole in a column, at the column width, once it is laid out (see
/// [`paragraph_group`]). Nothing inside it may break on its own terms: a float,
/// an absolutely positioned box or a column container. A `flow-root` box of
/// lines is a paragraph that breaks between them instead.
pub(super) fn is_whole_formatting_context_box(tree: &LayoutSession<'_>, child: usize) -> bool {
    let node = layout_node(tree, child);
    let style = style_of(tree, child);
    matches!(
        node.display(),
        DisplayValue::FlowRoot | DisplayValue::Flex | DisplayValue::Grid | DisplayValue::Table
    ) && lineless::is_plain_box_apart_from_display(tree, child, false)
        && !node
            .authored_writing_mode
            .is_some_and(WritingMode::is_vertical)
        && !style.margin().top.is_auto()
        && !style.margin().bottom.is_auto()
        && holds_text_and_no_breaking_box(tree, child)
}

/// Whether `child` is an in-flow block-level `<button>`. A button is
/// monolithic: a column end never breaks inside it, so it goes whole to a
/// column that holds it, as pagination keeps it whole on a page.
pub(super) fn is_whole_button(tree: &LayoutSession<'_>, child: usize) -> bool {
    let node = layout_node(tree, child);
    let style = style_of(tree, child);
    node.is_html_button()
        // A button that is a column container lays its own lines out in
        // columns, which a single whole piece would replace.
        && !node.is_multicol_container()
        && !node.display().is_inline_level()
        && node.display() != DisplayValue::Contents
        && !node.layout_position().is_out_of_flow()
        && !style.float().is_floated()
        && style.clear() == Clear::None
        && !node
            .authored_writing_mode
            .is_some_and(WritingMode::is_vertical)
        && !sets_break_in_columns(node.break_before)
        && !sets_break_in_columns(node.break_after)
        && !style.margin().top.is_auto()
        && !style.margin().bottom.is_auto()
        && insets_are_a_relative_offset(tree, child)
}

/// The most boxes a formatting-context box may hold for the planner to place
/// it whole, so that checking a very large one stays cheap.
pub(super) const MAX_WHOLE_BOX_DESCENDANTS: usize = 256;

/// Whether the boxes inside `id`, at most [`MAX_WHOLE_BOX_DESCENDANTS`] of
/// them, hold text, which makes lines, and include no float, no absolutely
/// positioned box and no column container. A box with no text inside has no
/// lines to keep whole, so the strategies that slice boxes take it.
fn holds_text_and_no_breaking_box(tree: &LayoutSession<'_>, id: usize) -> bool {
    let mut pending = layout_node(tree, id).children.clone();
    let mut seen = 0usize;
    let mut text = false;
    while let Some(child) = pending.pop() {
        seen += 1;
        let node = layout_node(tree, child);
        if seen > MAX_WHOLE_BOX_DESCENDANTS {
            return false;
        }
        if !node.is_in_document() || node.is_display_none() {
            continue;
        }
        match &node.data {
            NodeData::Text(content) => text |= !content.text_content.trim().is_empty(),
            _ if is_floated(tree, child)
                || node.layout_position() == Position::Absolute
                || node.is_multicol_container() =>
            {
                return false;
            }
            _ => pending.extend(node.children.iter().copied()),
        }
    }
    text
}

/// Whether the padding and border above the first line and below the last of
/// a paragraph are accepted, which only a stream that places them with the
/// lines of each piece can do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockEdges {
    /// The paragraph has none.
    Refused,
    /// The pieces of the paragraph carry them: they slice them, or each
    /// piece repeats them with `box-decoration-break: clone`.
    Sliced,
}

/// The block size of the padding and border above the first line and below
/// the last of a box.
fn block_edges(layout: &BoxLayout) -> (f32, f32) {
    (
        layout.padding.top + layout.border.top,
        layout.padding.bottom + layout.border.bottom,
    )
}

/// Whether the pieces of the box `node` cut at a column end can carry its
/// block edges (CSS Fragmentation 3, 5.4). With `box-decoration-break: slice`
/// each piece paints the whole box, cut at its breaks, so the padding and
/// border of an edge show where the box begins or ends only; with `clone`
/// each piece is a box of its own around its lines. An effect applied to the
/// box as one image, which pieces painted one by one would each apply apart,
/// keeps the box whole.
fn cuts_block_edges(node: &crate::node::Node) -> bool {
    !node.paints_whole_box_group
}

/// Whether a right-to-left parent aligns `child` to its right edge, which
/// happens to a block narrower than the parent's content box. The stream of
/// boxes without lines places such a block at the right of its column, but
/// the strategies that place lines, scroll containers, column containers and
/// flex containers place it from the left, so they leave it to the single
/// chain or to the placement of each child.
fn is_right_aligned_in_parent(tree: &LayoutSession<'_>, child: usize) -> bool {
    let rtl_parent = tree
        .taffy_parent_of(child)
        .is_some_and(|parent| style_of(tree, parent).direction() == TaffyDirection::Rtl);
    rtl_parent
        && !(layout_node(tree, child).multicol_auto_width && {
            let style = style_of(tree, child);
            style.min_size().width.is_auto() && style.max_size().width.is_auto()
        })
}

fn multicol_has_plain_paragraph_chain(tree: &LayoutSession<'_>, parent: usize) -> bool {
    if tree.nodes[parent].ifc.is_some() {
        return false;
    }
    only_element_child(tree, parent)
        .and_then(|child| plain_paragraph_chain_leaf(tree, child))
        .is_some()
}

/// Whether `parent` holds one wrapper whose flow the columns take (see
/// [`paragraph_group::wrapped_paragraphs`]) and that holds one paragraph and
/// nothing else that takes room: a chain of wrappers that the strategies for
/// plain chains refuse, such as one with padding at its sides, which the
/// paragraph planner places at its inset. Each wrapper of the chain paints
/// nothing, as the pieces of a painted one in columns of a set height are
/// not placed beside the lines they hold, and is as tall as what it holds.
fn multicol_has_one_wrapped_paragraph(tree: &LayoutSession<'_>, parent: usize) -> bool {
    let lines = tree.nodes[parent].ifc.is_some();
    let Some(child) = only_element_child(tree, parent).filter(|_| !lines) else {
        return false;
    };
    if !paragraph_group::is_flow_wrapper(tree, child)
        || paragraph_group::wrapped_paragraphs(tree, child) != Some(1)
    {
        return false;
    }
    let mut pending = vec![child];
    while let Some(id) = pending.pop() {
        if tree.nodes[id].ifc.is_some() {
            continue;
        }
        if paragraph_group::paints_pieces(tree, id)
            || !paragraph_group::height_follows_content(tree, id)
        {
            return false;
        }
        // Only the boxes that join the flow, as `wrapped_paragraphs` takes
        // them, need checking.
        pending.extend(flow_children(tree, id).into_iter().filter(|&child| {
            let node = &tree.nodes[child];
            node.kind() == NodeKind::Element && node.is_in_document() && !node.is_display_none()
        }));
    }
    true
}

/// The only rendered element child of `parent`, if it has exactly one.
fn only_element_child(tree: &Document, parent: usize) -> Option<usize> {
    let mut children = flow_children(tree, parent).into_iter().filter(|&child| {
        tree.nodes[child].is_in_document()
            && tree.nodes[child].kind() == NodeKind::Element
            && !tree.nodes[child].is_display_none()
    });
    let child = children.next()?;
    children.next().is_none().then_some(child)
}

/// The paragraph at the end of the chain that starts at `start`, when every
/// box of the chain, the paragraph included, is a plain block in the flow:
/// no margin, padding, border, float, authored size, size containment or
/// column span, so its height follows its content, and each box but the last
/// holds nothing but the next one, clips nothing and paints no effect sized
/// from its whole box, as the pieces of the paragraph in the later columns
/// lie outside its box. The paragraph breaks between its lines and holds no
/// box but atomic inlines.
fn plain_paragraph_chain_leaf(tree: &LayoutSession<'_>, start: usize) -> Option<usize> {
    let mut current = start;
    loop {
        let node = layout_node(tree, current);
        let style = style_of(tree, current);
        let zero_margin = LengthPercentageAuto::length(0.0);
        let overflow = style.overflow();
        let margin = style.margin();
        let clips = node.ifc.is_none()
            && (overflow.x != Overflow::Visible || overflow.y != Overflow::Visible);
        // A slice of a wrapper cannot reproduce an effect sized from its
        // whole box.
        let painted = node.ifc.is_none() && node.paints_whole_box_effects;
        if clips
            || painted
            // The paragraph at the end may be a list item, whose marker sits on
            // its first line. A `flow-root` box of the chain starts a
            // formatting context, which changes nothing here: no box of the
            // chain has a margin to collapse or a float to hold.
            || !(matches!(node.display(), DisplayValue::Block | DisplayValue::FlowRoot)
                || node.ifc.is_some() && node.display() == DisplayValue::ListItem)
            || style.float().is_floated()
            || margin.top != zero_margin
            || margin.right != zero_margin
            || margin.bottom != zero_margin
            || margin.left != zero_margin
            || style.padding() != Edges::splat(LengthPercentage::ZERO)
            || style.border() != Edges::splat(LengthPercentage::ZERO)
            || !node.multicol_auto_width
            || !style.min_size().width.is_auto()
            || !style.max_size().width.is_auto()
            || !style.size().height.is_auto()
            || !style.min_size().height.is_auto()
            || !style.max_size().height.is_auto()
            || node.size_containment.height
            || node.column_span_all
            || node.break_inside != raikiri_style::property::BreakInside::Auto
            || sets_break_in_columns(node.break_before)
            || sets_break_in_columns(node.break_after)
        {
            return None;
        }
        if node.ifc.is_some() {
            return (node.ifc_writing_mode() == Some(shodo::geometry::WritingMode::HorizontalTb)
                && paragraph_boxes_are_atomic(tree, current)
                && !multicol_subtree_has_float(tree, current))
            .then_some(current);
        }
        current = only_element_child(tree, current)?;
    }
}

/// The paragraph at the end of the chain that starts at the wrapper `start`,
/// as [`plain_paragraph_chain_leaf`] finds it, when the wrapper fills its box
/// with a color and the paragraph is all it holds. Generated content of a box
/// of the chain is no arena child, so it would lie beside the paragraph in a
/// box that is cut at the columns of the paragraph.
fn painted_wrapper_leaf(tree: &LayoutSession<'_>, start: usize) -> Option<usize> {
    let leaf = plain_paragraph_chain_leaf(tree, start)?;
    let mut current = start;
    while current != leaf {
        if tree.nodes[current].has_before_or_after_content {
            return None;
        }
        current = only_element_child(tree, current)?;
    }
    Some(leaf)
}

#[allow(clippy::too_many_arguments)]
fn relayout_nested_multicol_children(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    context: FragmentationContext,
    border_box_size: Size<f32>,
    has_fragmentainer_height_constraint: bool,
    bounded_by_maximum: bool,
    content_origin: Point<f32>,
    block_end_inset: f32,
) -> f32 {
    let index = usize::from(node_id);
    let fallback_height = border_box_size.height;
    let rendered = |tree: &LayoutSession<'_>, children: Vec<usize>| -> Vec<usize> {
        children
            .into_iter()
            .filter(|&child| {
                tree.nodes[child].is_in_document() && !tree.nodes[child].is_display_none()
            })
            .collect()
    };
    let mut children = rendered(tree, flow_children(tree, index));
    let has_spanners = children
        .iter()
        .any(|&child| spanning::is_spanner(tree, child));
    // The children of transparent wrappers that hold floats take their place
    // among the container's own, as long as the columns can lay those out
    // with the floats (see `multicol_has_direct_float`).
    let mut wrappers = Vec::new();
    if !has_spanners && multicol_has_direct_float(tree, index) {
        let (flattened, opened) = float_flow_children(tree, index);
        if !opened.is_empty() {
            children = rendered(tree, flattened);
            wrappers = opened;
        }
    }
    if has_spanners {
        spanning::retire_preliminary_fragments(tree, &children);
    }
    tree.fragment_tree.retire_previous_roots(index);
    let Some(container_fragment) = tree
        .fragment_tree
        .try_push(crate::fragment::LayoutFragment {
            node_id: index,
            parent: None,
            fragmentainer: context.column_index,
            rect: crate::fragment::FragmentRect {
                x: context.origin_x,
                y: context.origin_y,
                width: border_box_size.width,
                height: fallback_height,
            },
            fragmentainer_clip: None,
            fragment_index: 0,
            fragment_count: 1,
            line_start: None,
            line_end: None,
        })
    else {
        return fallback_height;
    };
    tree.nodes.clear_column_groups_and_rows(index);
    let used = if has_spanners {
        spanning::layout(
            tree,
            index,
            &children,
            container_fragment,
            context,
            border_box_size,
            content_origin,
            block_end_inset,
        )
    } else {
        // The boxes inside each opened wrapper stand relative to the
        // container while the columns place them, outer wrappers first.
        for &wrapper in &wrappers {
            shift_flow_children(tree, wrapper, tree.nodes[wrapper].layout.location);
        }
        let used = layout_column_group(
            tree,
            index,
            &children,
            0,
            container_fragment,
            context,
            border_box_size,
            content_origin,
            block_end_inset,
            tree.context.fragmentation_stack.len() <= 1
                && context.available_height.is_none()
                && !tree.context.unpaged_plain_columns,
            bounded_by_maximum,
        );
        // Then relative to their wrapper again, inner wrappers first, each
        // wrapper moved to where its boxes went (see `place_opened_wrapper`).
        for &wrapper in wrappers.iter().rev() {
            place_opened_wrapper(
                tree,
                wrapper,
                context,
                content_origin,
                used - block_end_inset,
            );
            let origin = tree.nodes[wrapper].layout.location;
            shift_flow_children(
                tree,
                wrapper,
                Point {
                    x: -origin.x,
                    y: -origin.y,
                },
            );
        }
        used
    };
    let fragment_height = if tree
        .nodes
        .multicol_style(index)
        .is_some_and(|style| style.height_definite)
    {
        fallback_height
    } else if has_fragmentainer_height_constraint {
        used.min(fallback_height)
    } else {
        used
    };
    if let Some(fragment) = tree.fragment_tree.fragments.get_mut(container_fragment) {
        fragment.rect.height = fragment_height;
    } // cov:ignore: the successful try_push index remains stable throughout recursive group layout.
    used
}

/// Give `wrapper`, a transparent wrapper whose children the columns of
/// `context` placed as the container's own (in the container's coordinates),
/// the box its children reach: it starts at the top of its first child, in
/// that child's column, and ends below its last child in that column, or at
/// `columns_end`, the end of the columns, when its children go on in later
/// columns. `None` when it has no child to place it by, which leaves it as it
/// is.
fn place_opened_wrapper(
    tree: &mut LayoutSession<'_>,
    wrapper: usize,
    context: FragmentationContext,
    content_origin: Point<f32>,
    columns_end: f32,
) -> Option<()> {
    let children: Vec<usize> = flow_children(tree, wrapper)
        .into_iter()
        .filter(|&child| is_rendered_element(tree, child))
        .collect();
    let first = *children.first()?;
    let column = column_at(
        context,
        tree.nodes[first].layout.location.x - content_origin.x,
    );
    // Floats keep their margins apart from the wrapper's; the margins of a
    // block collapse through the wrapper's edges.
    let margin_box = |tree: &LayoutSession<'_>, child: usize| {
        let layout = tree.nodes[child].layout;
        if is_floated(tree, child) {
            (
                layout.location.y - layout.margin.top,
                layout.location.y + layout.size.height + layout.margin.bottom,
            )
        } else {
            (layout.location.y, layout.location.y + layout.size.height)
        }
    };
    let top = margin_box(tree, first).0;
    let mut bottom = top;
    for &child in &children {
        if column_at(
            context,
            tree.nodes[child].layout.location.x - content_origin.x,
        ) != column
        {
            bottom = bottom.max(columns_end);
            break;
        }
        bottom = bottom.max(margin_box(tree, child).1);
    }
    let mut layout = tree.nodes[wrapper].layout;
    layout.location = Point {
        x: content_origin.x + context.column_offset_x(column),
        y: top,
    };
    layout.size.height = bottom - top;
    tree.set_unrounded_layout(NodeId::from(wrapper), &layout);
    Some(())
}

/// The column of `context` that a box `x` right of the container's content
/// box starts in.
fn column_at(context: FragmentationContext, x: f32) -> usize {
    let step = (context.column_width + context.column_gap).max(f32::EPSILON);
    let column = if context.rtl {
        ((context.available_width - context.column_width - x) / step - LINE_EPSILON).ceil()
    } else {
        (x / step + LINE_EPSILON).floor()
    };
    column.max(0.0) as usize
}

/// Move each child of `wrapper` in flow by `offset`.
fn shift_flow_children(tree: &mut LayoutSession<'_>, wrapper: usize, offset: Point<f32>) {
    for child in flow_children(tree, wrapper) {
        let mut layout = tree.nodes[child].layout;
        layout.location.x += offset.x;
        layout.location.y += offset.y;
        tree.set_unrounded_layout(NodeId::from(child), &layout);
    }
}

/// Place the boxes inside the wrapper that the `entry`th child of `group`
/// is, where the columns of `context` put them: each relative to the wrapper
/// that holds it, whose box starts with its first box. Returns the columns
/// their lines reach.
fn place_wrapped_boxes(
    tree: &mut LayoutSession<'_>,
    group: &paragraph_group::Group,
    entry: usize,
    context: FragmentationContext,
) -> Vec<usize> {
    let mut columns = Vec::new();
    for wrapped in group.wrapped(entry) {
        let (placement, parent) = (&wrapped.placement, &wrapped.parent);
        let parent_layout = tree.nodes[wrapped.parent_node].layout;
        let mut layout = tree.nodes[wrapped.node].layout;
        // The box stands at the start of the wrapper's content box, which
        // starts at the left of the wrapper's first column, in its own. The
        // painter adds only the block offset of a box inside a wrapper, so the
        // box keeps the inline offset of its `position: relative` insets here,
        // as block flow gives it.
        let content_width = parent_layout.size.width
            - parent_layout.border.left
            - parent_layout.border.right
            - parent_layout.padding.left
            - parent_layout.padding.right;
        let inline_offset = relative_offset_in(
            &style_of(tree, wrapped.node),
            content_width,
            style_of(tree, wrapped.parent_node).direction() == TaffyDirection::Rtl,
        );
        layout.location = Point {
            x: parent_layout.border.left
                + parent_layout.padding.left
                + layout.margin.left
                + inline_offset
                + context.column_offset_x(placement.first_column)
                - context.column_offset_x(parent.first_column),
            y: placement.first_y - parent.first_y,
        };
        // A sliced box keeps its whole block size, which its pieces share.
        if !placement.sliced {
            layout.size.height = placement.first_height;
        }
        tree.set_unrounded_layout(NodeId::from(wrapped.node), &layout);
        leave_block_offset_to_painter(tree, wrapped.node);
        if let Some(root) = tree.nodes[wrapped.node].ifc.as_mut() {
            // A sliced box holds its lines in its first piece, unless a column
            // end breaks between them.
            root.multicol_fragments = Some(
                placement
                    .fragments
                    .iter()
                    .filter(|range| !placement.sliced || range.line_start < range.line_end)
                    .copied()
                    .collect(),
            );
            root.multicol_fragment_origins_recorded = true;
        }
        columns.extend(
            placement
                .fragments
                .iter()
                .filter(|range| range.line_start < range.line_end)
                .map(|range| range.fragmentainer),
        );
        // A sliced box occupies every column a piece of it reaches.
        if placement.sliced {
            columns.extend(placement.first_column..=placement.last_column);
        }
        let column_context = context.in_column(
            placement.first_column,
            context.origin_x + context.column_offset_x(placement.first_column),
            context.origin_y + placement.first_y - layout.margin.top,
        );
        refresh_paragraph_boxes(
            tree,
            wrapped.node,
            column_context,
            FlexFloatChain::of_ancestors(tree, wrapped.node),
        );
    }
    columns
}

/// Record the pieces of the boxes inside the wrapper that the `entry`th child
/// of `group` is, whose fragment is `wrapper_fragment`: a fragment for each
/// wrapper inside it, and one for each piece of a paragraph, under the
/// fragment of the wrapper that holds it. `None` when the fragments run out.
fn record_wrapped_fragments(
    tree: &mut LayoutSession<'_>,
    group: &paragraph_group::Group,
    entry: usize,
    wrapper_fragment: usize,
    wrapper_pieces: WrapperPieces,
    context: FragmentationContext,
) -> Option<()> {
    // The pieces of each wrapper by column, which hold what it holds there.
    let mut homes = HashMap::new();
    homes.insert(
        tree.fragment_tree.fragments[wrapper_fragment].node_id,
        wrapper_pieces,
    );
    for wrapped in group.wrapped(entry) {
        let pieces = homes.get(&wrapped.parent_node)?;
        let parent_fragment = pieces.first;
        let layout = tree.nodes[wrapped.node].layout;
        let lines = tree.nodes[wrapped.node]
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .filter(|_| !wrapped.placement.fragments.is_empty());
        // A sliced box with no lines has a piece in each column it reaches.
        let sliced_leaf =
            lines.is_none() && wrapped.placement.sliced && wrapped.placement.fragments.len() > 1;
        if lines.is_none() && !sliced_leaf {
            let placement = &wrapped.placement;
            let mut piece = crate::fragment::LayoutFragment {
                node_id: wrapped.node,
                parent: Some(parent_fragment),
                fragmentainer: wrapped.placement.first_column,
                rect: crate::fragment::FragmentRect {
                    x: layout.location.x,
                    y: layout.location.y,
                    width: layout.size.width,
                    height: layout.size.height,
                },
                fragmentainer_clip: None,
                fragment_index: 0,
                fragment_count: 1,
                line_start: None,
                line_end: None,
            };
            pieces.home(&mut piece);
            let fragment = tree.fragment_tree.try_push(piece)?;
            let own = match wrapped.end {
                Some(end) => {
                    let outer = homes.get(&wrapped.parent_node)?.clone();
                    let pieces = push_wrapper_pieces(
                        tree,
                        wrapped.node,
                        fragment,
                        placement,
                        end,
                        group.height,
                        context,
                        Some(&outer),
                    );
                    pieces?
                }
                None => WrapperPieces::single(fragment),
            };
            homes.insert(wrapped.node, own);
            continue;
        }
        let extents: Vec<(f32, f32)> = lines.map_or_else(Vec::new, |lines| {
            lines
                .lines
                .iter()
                .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
                .collect()
        });
        let count = wrapped.placement.fragments.len();
        let sliced = wrapped.placement.sliced;
        // A box whose height is authored keeps it when it stands whole in one
        // column, even where its lines end short of it.
        let authored =
            (count == 1 && is_sized_paragraph(tree, wrapped.node)).then_some(layout.size.height);
        // The top of the columns in the space of the wrapper's fragment.
        let columns_top = -wrapped.parent.first_y;
        // What the pieces of a sliced box took of its block size so far.
        let mut taken = 0.0f32;
        // A sliced box whose decorations slice paints whole in each piece,
        // moved up by what the earlier pieces took, and the column clips it.
        let whole_box = (sliced && lineless::slices_decorations(tree, wrapped.node))
            .then_some(layout.size.height);
        for (index, range) in wrapped.placement.fragments.iter().enumerate() {
            let y = layout.location.y + range.y;
            let last = if sliced {
                index + 1 == count
            } else {
                range.line_end >= extents.len()
            };
            let height = if let Some(height) = authored {
                height
            } else if sliced {
                // Each piece of a sliced box but the last fills its column,
                // and the last holds what is left of it.
                if index == 0 {
                    wrapped.placement.first_height
                } else if last {
                    (layout.size.height - taken).max(0.0)
                } else {
                    group.height
                }
            } else if last {
                let first = extents.get(range.line_start).map_or(0.0, |extent| extent.0);
                extents
                    .get(range.line_end.saturating_sub(1))
                    .map_or(0.0, |extent| extent.1)
                    - first
            } else {
                (columns_top + group.height - y).max(0.0)
            };
            let rect = crate::fragment::FragmentRect {
                x: layout.location.x + range.x,
                y,
                width: layout.size.width,
                height,
            };
            // A piece of a sliced box past its first holds none of its lines,
            // and is placed as a box, so the column it is in counts as used.
            let holds_lines = !sliced_leaf && (!sliced || range.line_start < range.line_end);
            // The clip cuts a piece at the block edges of its column, so the
            // lines of its neighbours stay out, and leaves the inline axis
            // open. The edge where the paragraph begins or ends has no
            // neighbour behind it; a sliced box ends where its column does.
            let clip = (count > 1).then(|| {
                let reach = if sliced {
                    0.0
                } else {
                    paragraph_group::BLOCK_INK_REACH
                };
                let top = if index == 0 {
                    columns_top - reach
                } else {
                    columns_top
                };
                let column_bottom = columns_top + group.height;
                // The first piece of a sliced box ends above the column end
                // when its block-end border and padding went on alone; its
                // clip ends with it, so that only the next piece paints them.
                let bottom = if sliced && index == 0 && !last {
                    (y + height).min(column_bottom)
                } else {
                    column_bottom + if last { reach } else { 0.0 }
                };
                let window = crate::fragment::FragmentRect {
                    x: rect.x,
                    y: top,
                    width: context.column_width,
                    height: bottom - top,
                };
                // The lines of a piece that holds them are its column's
                // alone, so the cut keeps only the box's own decorations out
                // of the neighbouring columns, and the ink of the lines shows
                // past it, as in Chromium.
                if holds_lines {
                    paragraph_group::decoration_clip(window)
                } else {
                    paragraph_group::inline_open_clip(window)
                }
            });
            let mut piece = crate::fragment::LayoutFragment {
                node_id: wrapped.node,
                parent: Some(parent_fragment),
                fragmentainer: range.fragmentainer,
                rect: lineless::sliced_rect(rect, whole_box.map(|whole| (taken, whole))),
                fragmentainer_clip: clip,
                fragment_index: index,
                fragment_count: count,
                line_start: holds_lines.then_some(range.line_start),
                line_end: holds_lines.then_some(range.line_end),
            };
            pieces.home(&mut piece);
            tree.fragment_tree.try_push(piece)?;
            taken += height;
        }
    }
    Some(())
}

/// Give `wrapper`, a wrapper whose boxes joined the flow, a piece in each
/// column its border box reaches, from where `placement` starts it, its
/// first column and block offset, to `end`, where it ends, in columns
/// `column_height` tall: its first piece `first_fragment`, which holds its
/// boxes, and one more for each column after it, which paint its background
/// and borders there. The piece in the column its content ends in ends there
/// when the padding below the wrapper went whole to a later column. A
/// wrapper that paints neither keeps its one piece. A wrapper that slices
/// its block-axis border and padding paints whole in each piece, moved up by
/// what the earlier pieces took, and the column clips it. `None` when the
/// fragments run out.
#[allow(clippy::too_many_arguments)]
fn push_wrapper_pieces(
    tree: &mut LayoutSession<'_>,
    wrapper: usize,
    first_fragment: usize,
    placement: &paragraph_group::Placement,
    end: (usize, f32),
    column_height: f32,
    context: FragmentationContext,
    outer: Option<&WrapperPieces>,
) -> Option<WrapperPieces> {
    let start = (placement.first_column, placement.first_y);
    // A wrapper inside one that has pieces gets pieces too, even when it
    // paints nothing, so that what it holds in each column sits in the
    // outer wrapper's piece there, which paints before it.
    let inside_pieces = outer.is_some_and(|outer| !outer.by_column.is_empty());
    let mut own = WrapperPieces::single(first_fragment);
    // Boxes that overflow the wrapper's height reach columns past its end,
    // where it has pieces with no height that hold them.
    let last = placement
        .overflow_column
        .map_or(end.0, |column| column.max(end.0));
    if !(paragraph_group::paints_pieces(tree, wrapper) || inside_pieces) || last <= start.0 {
        return Some(own);
    }
    let first = tree.fragment_tree.fragments[first_fragment];
    let column_top = first.rect.y - start.1;
    let count = last - start.0 + 1;
    let heights: Vec<f32> = (start.0..=last)
        .map(|column| {
            let top = if column == start.0 { start.1 } else { 0.0 };
            let bottom = match placement.content_end {
                _ if column > end.0 => top,
                _ if column == end.0 => end.1,
                Some((content_column, y)) if column == content_column => y.min(column_height),
                // Columns past the one the content ends in hold none of it.
                Some((content_column, _)) if column > content_column => top,
                _ => column_height,
            };
            (bottom - top).max(0.0)
        })
        .collect();
    let total: f32 = heights.iter().sum();
    let sliced = lineless::slices_decorations(tree, wrapper);
    let mut taken = 0.0f32;
    for (index, height) in heights.into_iter().enumerate() {
        let column = start.0 + index;
        let top = if index == 0 { start.1 } else { 0.0 };
        let rect = crate::fragment::FragmentRect {
            x: first.rect.x + context.column_offset_x(column) - context.column_offset_x(start.0),
            y: column_top + top,
            height,
            ..first.rect
        };
        // The clip cuts the box of the piece where the wrapper breaks, and
        // leaves the edges where it begins and ends open, as a paragraph's
        // are. What the wrapper holds has pieces of its own in their
        // columns, so the clip leaves it alone, and the ink of its lines
        // shows past the break, as in Chromium.
        let above = if index == 0 {
            paragraph_group::BLOCK_INK_REACH
        } else {
            0.0
        };
        // The pieces from the column the wrapper ends in on leave their
        // ends open too: the boxes that overflow its height go on there.
        let open_end = column >= end.0;
        let below = if open_end {
            paragraph_group::BLOCK_INK_REACH
        } else {
            0.0
        };
        // A piece that ends above its column's end is cut there.
        let window = if open_end {
            column_height
        } else {
            (top + height).min(column_height)
        };
        let fragment = crate::fragment::LayoutFragment {
            fragmentainer: first.fragmentainer + index,
            rect: lineless::sliced_rect(rect, sliced.then_some((taken, total))),
            fragmentainer_clip: Some(paragraph_group::decoration_clip(
                crate::fragment::FragmentRect {
                    y: column_top - above,
                    height: window + above + below,
                    ..rect
                },
            )),
            fragment_index: index,
            fragment_count: count,
            ..first
        };
        if index == 0 {
            tree.fragment_tree.fragments[first_fragment] = fragment;
        } else {
            // What the wrapper holds in this column sits in this piece,
            // moved by as much as the piece is from the first.
            let offset = (
                fragment.rect.x - first.rect.x,
                fragment.rect.y - first.rect.y,
            );
            let mut fragment = fragment;
            if let Some(outer) = outer {
                outer.rehome(&mut fragment, first.fragmentainer);
            }
            let id = tree.fragment_tree.try_push(fragment)?;
            own.by_column.insert(column, (id, offset));
        }
        taken += height;
    }
    Some(own)
}

/// The pieces of a wrapper whose boxes joined the flow: its first, which
/// holds the boxes of its first column, and one for each later column its
/// border box reaches, with how far each is from the first in the space of
/// the first's parent. Each column's piece holds what the wrapper holds in
/// that column, so it paints over the piece's background and borders, as
/// the lines in a later column of a painted wrapper must.
#[derive(Clone)]
struct WrapperPieces {
    first: usize,
    by_column: HashMap<usize, (usize, (f32, f32))>,
}

impl WrapperPieces {
    fn single(first: usize) -> Self {
        Self {
            first,
            by_column: HashMap::new(),
        }
    }

    /// Put `fragment`, which is placed in the space of the first piece, in
    /// the piece of its column, if the wrapper has one there.
    fn home(&self, fragment: &mut crate::fragment::LayoutFragment) {
        if let Some(&(id, (dx, dy))) = self.by_column.get(&fragment.fragmentainer) {
            fragment.parent = Some(id);
            fragment.translate(-dx, -dy);
        }
    }

    /// Put `fragment`, a piece of a wrapper inside this one whose first
    /// piece is in `first_column`, and which is placed in the space of the
    /// parent of that first piece, in the piece of this wrapper in its own
    /// column.
    fn rehome(&self, fragment: &mut crate::fragment::LayoutFragment, first_column: usize) {
        let from = self
            .by_column
            .get(&first_column)
            .map_or((0.0, 0.0), |&(_, offset)| offset);
        let (parent, to) = self
            .by_column
            .get(&fragment.fragmentainer)
            .map_or((self.first, (0.0, 0.0)), |&(id, offset)| (id, offset));
        fragment.parent = Some(parent);
        fragment.translate(from.0 - to.0, from.1 - to.1);
    }
}

/// Whether a column end broke between the lines of the sliced box placed at
/// `placement`, so that more than one of its pieces holds lines.
fn splits_lines(placement: &paragraph_group::Placement) -> bool {
    placement.sliced
        && placement
            .fragments
            .iter()
            .any(|piece| piece.line_start > 0 && piece.line_start < piece.line_end)
}

/// Record the pieces of `child`, a box with no lines that `placement` slices
/// between columns of `column_height`: its first piece `first_fragment`,
/// pushed under the container, and one more for each column after it. Each
/// piece but the last fills its column to the end; the last holds what is
/// left of `total`, the box's block size, which the node keeps. A box that
/// slices its decorations, and a flex or grid container that shows what it
/// holds in each piece, paint whole in each piece, moved up by what the
/// earlier pieces took, and the column clips them; a container whose boxes
/// overflow it does too where `past_end` says `placement` continues them.
/// `None` when the fragments run out.
fn push_sliced_box_pieces(
    tree: &mut LayoutSession<'_>,
    child: usize,
    first_fragment: usize,
    placement: &paragraph_group::Placement,
    total: f32,
    column_height: f32,
    past_end: bool,
) -> Option<()> {
    let first = tree.fragment_tree.fragments[first_fragment];
    let mut layout = tree.nodes[child].layout;
    layout.size.height = total;
    tree.set_unrounded_layout(NodeId::from(child), &layout);
    // A container shows what it holds in each piece, so its pieces are the
    // whole box moved up, like those that slice their decorations.
    let sliced = lineless::slices_decorations(tree, child)
        || lineless::slices_like_empty_box(tree, child, total, past_end);
    let column_top = first.rect.y - placement.first_y;
    let count = placement.fragments.len();
    // Whether a column end broke between the lines of the box, so that more
    // than one of its pieces holds lines. Such a box has no padding or border
    // above or below its lines, so a piece that holds lines starts with them.
    let split = splits_lines(placement);
    let mut taken = 0.0f32;
    for (index, piece) in placement.fragments.iter().enumerate() {
        let height = if index == 0 {
            placement.first_height
        } else if index + 1 == count {
            total - taken
        } else {
            column_height
        }
        .max(0.0);
        let holds_lines = split && piece.line_start < piece.line_end;
        let rect = crate::fragment::FragmentRect {
            x: first.rect.x + piece.x,
            y: first.rect.y + piece.y,
            height,
            ..first.rect
        };
        let fragment = crate::fragment::LayoutFragment {
            fragmentainer: first.fragmentainer
                + piece.fragmentainer.checked_sub(placement.first_column)?,
            rect: lineless::sliced_rect(rect, sliced.then_some((taken, total))),
            // The first piece ends above the column end when the box's
            // block-end border and padding went on alone; its clip ends with
            // it, so that only the next piece paints them.
            fragmentainer_clip: Some(paragraph_group::inline_open_clip(
                crate::fragment::FragmentRect {
                    y: column_top,
                    height: if sliced && index == 0 && count > 1 {
                        (placement.first_y + placement.first_height).min(column_height)
                    } else {
                        column_height
                    },
                    ..rect
                },
            )),
            fragment_index: index,
            fragment_count: count,
            // A piece that holds lines, when a column end broke between
            // them, names the ones it holds.
            line_start: if split {
                holds_lines.then_some(piece.line_start)
            } else {
                first.line_start
            },
            line_end: if split {
                holds_lines.then_some(piece.line_end)
            } else {
                first.line_end
            },
            ..first
        };
        if index == 0 {
            tree.fragment_tree.fragments[first_fragment] = fragment;
        } else {
            tree.fragment_tree.try_push(fragment)?;
        }
        taken += height;
    }
    Some(())
}

/// Where a box with no lines, `needed` high from `top` in `column`, goes in
/// columns `height` tall, when it reaches past the end of that column: its
/// first piece runs to the end of the column and the next pieces start at
/// the tops of the columns after it. `last`, when set, is the last column
/// there is, which holds what is left of the box. `None` when the box ends in
/// its column, leaves less room there than a cut needs, or would take more
/// pieces than [`paragraph_group::MAX_SLICED_PIECES`].
fn sliced_leaf_placement(
    context: FragmentationContext,
    column: usize,
    top: f32,
    needed: f32,
    height: f32,
    last: Option<usize>,
) -> Option<paragraph_group::Placement> {
    let first_height = height - top;
    if first_height < paragraph_group::SLICE_MIN_ROOM
        || needed - first_height <= paragraph_group::SLICE_MIN_ROOM
        || !needed.is_finite()
        || height <= 0.0
    {
        return None;
    }
    // The columns after the first that the rest reaches, up to the last.
    let mut after =
        ((needed - first_height - paragraph_group::SLICE_MIN_ROOM) / height).floor() as usize + 1;
    if let Some(last) = last {
        after = after.min(last.checked_sub(column)?);
    }
    if after + 1 > paragraph_group::MAX_SLICED_PIECES {
        return None;
    }
    let piece = |at: usize, y: f32| MulticolTextFragment {
        line_start: 0,
        line_end: 0,
        fragmentainer: at,
        x: context.column_offset_x(at) - context.column_offset_x(column),
        y,
    };
    let mut fragments = vec![piece(column, 0.0)];
    fragments.extend((column + 1..=column + after).map(|at| piece(at, -top)));
    Some(paragraph_group::Placement {
        first_column: column,
        first_y: top,
        first_height,
        last_column: column + after,
        last_y: needed - first_height - (after - 1) as f32 * height,
        fragments,
        entry_column: column,
        entry_y: top,
        sliced: true,
        moved_whole: false,
        content_end: None,
        overflow_column: None,
    })
}

/// The column and the offset in it where a box placed in the pieces of
/// `placement`, between columns of `height`, ends `needed` below its top.
fn sliced_end(placement: &paragraph_group::Placement, needed: f32, height: f32) -> (usize, f32) {
    if needed - placement.first_height <= paragraph_group::SLICE_MIN_ROOM || height <= 0.0 {
        return (placement.first_column, placement.first_y + needed);
    }
    let after = ((needed - placement.first_height - paragraph_group::SLICE_MIN_ROOM) / height)
        .floor() as usize
        + 1;
    let after = after
        .min(placement.last_column - placement.first_column)
        .max(1);
    (
        placement.first_column + after,
        needed - placement.first_height - (after - 1) as f32 * height,
    )
}

/// The only paragraph of a balanced column container, with the line ranges
/// that balance it over the columns.
struct ParagraphBalance {
    /// The child of the container that holds the paragraph.
    child: usize,
    /// The paragraph: `child` itself, or the end of the chain of plain
    /// wrappers that starts at it.
    leaf: usize,
    fragments: Vec<MulticolTextFragment>,
    /// The height of the tallest column.
    height: f32,
    /// The height of the paragraph's lines in one column.
    stacked: f32,
}

/// The slack that lets floats whose widths add up to the column width share a
/// line, whatever rounding the widths carry.
const LINE_EPSILON: f32 = 0.01;

/// A float a column holds, by the margin box it takes.
#[derive(Clone, Copy)]
struct PlacedFloat {
    right: bool,
    /// The edge of the margin box that faces the middle of the column, from the
    /// left edge of the column.
    inner_edge: f32,
    /// The block offsets of the top and the bottom of the margin box from the
    /// top of the group.
    top: f32,
    bottom: f32,
}

/// Where a float goes among the floats before it: the block offset of the top
/// of its margin box, and the width the floats beside it take on each side.
#[derive(Clone, Copy)]
struct FloatSpot {
    top: f32,
    left: f32,
    right: f32,
}

/// The floats in a column that the floats after them may still sit beside,
/// placed by the rules of CSS 2 section 9.5.1.
///
/// A float is as high as it can be, but never above the top of a float before
/// it (rule 5), nor above the bottom of the floats it clears (rule 6), and it
/// moves down to the bottom of a float in its way until it fits (rules 2, 3 and
/// 7). The line keeps the floats whose margin boxes reach below the top of the
/// last float: the ones above can neither be beside a later float nor be
/// cleared below its top.
#[derive(Clone)]
struct FloatLine {
    /// The column of the line.
    column: usize,
    /// The block offset of the top of the last float from the top of the group,
    /// which is the least a float after it can have.
    top: f32,
    floats: Vec<PlacedFloat>,
    /// Where the first float of the line starts.
    start: f32,
    /// Where the in-flow block after the floats starts, as floats take no
    /// room in the flow: where the line starts, or where the blocks that
    /// flowed beside earlier floats of it end.
    next: f32,
    /// Every float of the line, in order, for the lines of the block after
    /// them to flow beside.
    placed: Vec<WrappedFloat>,
}

/// A float that the lines of the blocks after it flow beside: the size of its
/// margin box, its side, the block offset of its top in the column, and its
/// block-end margin.
#[derive(Clone, Copy)]
struct WrappedFloat {
    size: Size<f32>,
    right: bool,
    top: f32,
    margin_bottom: f32,
}

/// The floats of a column that the in-flow blocks after them flow beside
/// (CSS 2, 9.5): the column, where the floats start, where the next block
/// starts, and how low the floats reach.
struct ColumnFloatRun {
    column: usize,
    start: f32,
    next: f32,
    bottom: f32,
    /// How low the border boxes of the floats reach, without the margins
    /// below them, which the end of a column truncates.
    end: f32,
    floats: Vec<WrappedFloat>,
    /// The floats a float after the blocks may still sit beside.
    line: Vec<PlacedFloat>,
    /// The top of the last float, which a float after it is not above.
    top: f32,
}

impl ColumnFloatRun {
    fn of(line: &FloatLine) -> Self {
        Self {
            column: line.column,
            start: line.start,
            next: line.next,
            bottom: line
                .placed
                .iter()
                .map(|float| float.top + float.size.height)
                .fold(line.start, f32::max),
            end: line
                .placed
                .iter()
                .map(|float| float.top + float.size.height - float.margin_bottom)
                .fold(line.start, f32::max),
            floats: line.placed.clone(),
            line: line.floats.clone(),
            top: line.top,
        }
    }

    /// Whether a block with `clear` clears any of the floats.
    fn clears(&self, clear: Clear) -> bool {
        self.floats.iter().any(|float| match clear {
            Clear::None => false,
            Clear::Left => !float.right,
            Clear::Right => float.right,
            Clear::Both => true,
        })
    }

    /// The line of floats a float after the blocks joins, at the end of the
    /// last of them (CSS 2, 9.5.1 rule 6 keeps it no higher than that line).
    fn into_line(self) -> FloatLine {
        FloatLine {
            column: self.column,
            top: self.top.max(self.next),
            floats: self.line,
            start: self.start,
            next: self.next,
            placed: self.floats,
        }
    }
}

impl FloatLine {
    /// A line in `column` with no float on it, where a float goes from `top`.
    fn at(column: usize, top: f32) -> Self {
        Self {
            column,
            top,
            floats: Vec::new(),
            start: top,
            next: top,
            placed: Vec::new(),
        }
    }

    /// Where `float`, `needed` high with its margins, goes in a column of
    /// `column_width`.
    fn place(&self, float: ColumnFloat, needed: f32, column_width: f32) -> FloatSpot {
        let mut top = self.top;
        for placed in &self.floats {
            let cleared = match float.clear {
                Clear::Left => !placed.right,
                Clear::Right => placed.right,
                Clear::Both => true,
                Clear::None => false,
            };
            if cleared {
                top = top.max(placed.bottom);
            }
        }
        loop {
            // The edges the floats that reach into the float leave, and the
            // first bottom among them below its top.
            let (mut left, mut right) = (0.0f32, column_width);
            let mut next = f32::INFINITY;
            // A float with no height still has its place beside the floats that
            // reach its top.
            let reach = top + needed.max(LINE_EPSILON);
            for placed in self
                .floats
                .iter()
                .filter(|placed| placed.top < reach && placed.bottom > top)
            {
                if placed.right {
                    right = right.min(placed.inner_edge);
                } else {
                    left = left.max(placed.inner_edge);
                }
                next = next.min(placed.bottom);
            }
            // Moving down to the bottom of a float ends in a spot with no float
            // beside it, where the float stands whatever its width.
            if next.is_infinite() || left + float.margin_box_width <= right + LINE_EPSILON {
                return FloatSpot {
                    top,
                    left,
                    right: column_width - right,
                };
            }
            top = next;
        }
    }

    /// Put `float`, `needed` high, on the line at `spot`.
    fn push(&mut self, float: ColumnFloat, needed: f32, spot: FloatSpot, column_width: f32) {
        self.top = spot.top;
        self.floats.retain(|placed| placed.bottom > spot.top);
        self.floats.push(PlacedFloat {
            right: float.right,
            inner_edge: if float.right {
                column_width - spot.right - float.margin_box_width
            } else {
                spot.left + float.margin_box_width
            },
            top: spot.top,
            bottom: spot.top + needed,
        });
        self.placed.push(WrappedFloat {
            size: Size {
                width: float.margin_box_width,
                height: needed,
            },
            right: float.right,
            top: spot.top,
            margin_bottom: float.margin_bottom,
        });
    }
}

/// A float child of a column container: the side it floats to, the floats it
/// clears, the width of its margin box in a column, and the block-end margin
/// that a column end truncates.
#[derive(Clone, Copy)]
struct ColumnFloat {
    right: bool,
    clear: Clear,
    margin_box_width: f32,
    margin_bottom: f32,
}

impl ColumnFloat {
    /// The float `child` is, when it is one, `width` wide in a column of
    /// `column_width`.
    fn of(tree: &LayoutSession<'_>, child: usize, column_width: f32, width: f32) -> Option<Self> {
        let style = style_of(tree, child);
        style.float().is_floated().then(|| {
            let (left, right) = column_horizontal_margins(&style, column_width, width);
            Self {
                right: matches!(style.float(), Float::Right),
                clear: style.clear(),
                margin_box_width: left + width + right,
                // A column end truncates the margin below a float it may
                // break, but a monolithic float keeps its whole margin box.
                margin_bottom: if is_monolithic_float(tree, child) {
                    0.0
                } else {
                    column_child_layout(tree, child, column_width).margin.bottom
                },
            }
        })
    }
}

/// Whether `child` of the column container `parent` is a block whose lines
/// may flow beside the floats before it in its column: an in-flow block that
/// shares the container's float context. One that clears them does not (see
/// [`ColumnFloatRun::clears`]).
fn flows_beside_column_floats(tree: &LayoutSession<'_>, parent: usize, child: usize) -> bool {
    let node = layout_node(tree, child);
    node.kind() == NodeKind::Element
        && matches!(node.display(), DisplayValue::Block | DisplayValue::ListItem)
        && crate::layout::dispatch::block_flow::child_shares_parent_context(
            tree,
            NodeId::from(parent),
            NodeId::from(child),
        )
}

/// Set `root` up as a column of `column_width` holding the floats of `run`,
/// with the top of the run at its top.
fn replay_column_floats(
    root: &mut crate::layout::dispatch::block_flow::context::BlockContext<'_>,
    run: &ColumnFloatRun,
    column_width: f32,
) {
    use crate::layout::protocol::FloatDirection;

    root.set_width(column_width);
    root.set_origin_resolved(true);
    for float in &run.floats {
        root.place_floated_box(
            float.size,
            float.top - run.start,
            if float.right {
                FloatDirection::Right
            } else {
                FloatDirection::Left
            },
            Clear::None,
            false,
        );
    }
}

/// Lay out `child`, a block `width` wide with the top margin `margin_top`,
/// at `run.next` in a column of `column_width`, with the floats of `run`
/// beside it, so that its lines flow beside them. Its side margins resolve
/// against the column, and a right-to-left column puts a narrower block at
/// its right edge, as the columns place it.
#[allow(clippy::too_many_arguments)]
fn layout_beside_column_floats(
    tree: &mut LayoutSession<'_>,
    child: usize,
    inputs: LayoutInput,
    run: &ColumnFloatRun,
    column_width: f32,
    rtl: bool,
    margin_top: f32,
    width: f32,
) -> LayoutOutput {
    use crate::layout::dispatch::block_flow::context::BlockFormattingContext;

    let mut owner = BlockFormattingContext::new();
    let mut root = owner.root_block_context();
    replay_column_floats(&mut root, run, column_width);
    let (margin_left, margin_right) =
        column_horizontal_margins(&style_of(tree, child), column_width, width);
    let left = if rtl {
        column_width - margin_right - width
    } else {
        margin_left
    };
    let mut block = root.sub_context(
        run.next - run.start + margin_top,
        [left, (column_width - left - width).max(0.0)],
    );
    block.set_origin_resolved(true);
    tree.cache_clear_subtree(NodeId::from(child));
    tree.compute_child_layout_with_block_ctx(NodeId::from(child), inputs, Some(&mut block))
}

/// How an in-flow child of a column container goes after the floats before it
/// in its column.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BesideFloats {
    /// A block that shares their context: its lines flow beside them
    /// ([`flows_beside_column_floats`]).
    Flows,
    /// A box with a context of its own: its border box sits beside them
    /// where it fits ([`sits_beside_column_floats`]).
    Sits,
}

impl BesideFloats {
    /// How `child` of the column container `parent` goes after floats, if
    /// it goes beside them at all.
    fn of(tree: &LayoutSession<'_>, parent: usize, child: usize) -> Option<Self> {
        if flows_beside_column_floats(tree, parent, child) {
            Some(Self::Flows)
        } else if sits_beside_column_floats(tree, parent, child) {
            Some(Self::Sits)
        } else {
            None
        }
    }
}

/// Whether `child` of the column container `parent` is an in-flow block-level
/// box that establishes a formatting context of its own, such as one with
/// `overflow: hidden` or `display: flow-root`. Its border box goes beside the
/// floats before it in its column where it fits, and below them where it
/// does not (CSS 2, 9.5).
fn sits_beside_column_floats(tree: &LayoutSession<'_>, parent: usize, child: usize) -> bool {
    let node = layout_node(tree, child);
    node.kind() == NodeKind::Element
        && matches!(
            node.display(),
            DisplayValue::Block
                | DisplayValue::ListItem
                | DisplayValue::FlowRoot
                | DisplayValue::Flex
                | DisplayValue::Grid
        )
        && !style_of(tree, child).float().is_floated()
        // A nested column container keeps its own placement in the columns.
        && !tree.nodes[child].is_multicol_container()
        && !crate::layout::dispatch::block_flow::child_shares_parent_context(
            tree,
            NodeId::from(parent),
            NodeId::from(child),
        )
}

/// A child laid out after the floats of its column: its layout, the block
/// offset in the column where its top margin starts, and, for a box that sits
/// beside the floats, the offset of its border box from the left edge of the
/// column.
struct AfterColumnFloats {
    output: LayoutOutput,
    top: f32,
    x: Option<f32>,
}

/// Lay out `child`, which goes `kind` of beside floats, after the floats of
/// `run`: a block that shares their context at `run.next` with its lines
/// beside them, and a box with a context of its own in the first room beside
/// or below them that its border box fits, as block flow places it. `width`
/// is the border-box width the child has in the whole column.
#[allow(clippy::too_many_arguments)]
fn layout_after_column_floats(
    tree: &mut LayoutSession<'_>,
    kind: BesideFloats,
    child: usize,
    inputs: LayoutInput,
    run: &ColumnFloatRun,
    column_width: f32,
    rtl: bool,
    margin_top: f32,
    width: f32,
) -> AfterColumnFloats {
    use crate::layout::dispatch::block_flow::context::{BlockFormattingContext, BoxProbe};

    if kind == BesideFloats::Flows {
        return AfterColumnFloats {
            output: layout_beside_column_floats(
                tree,
                child,
                inputs,
                run,
                column_width,
                rtl,
                margin_top,
                width,
            ),
            top: run.next,
            x: None,
        };
    }
    let mut owner = BlockFormattingContext::new();
    let mut root = owner.root_block_context();
    replay_column_floats(&mut root, run, column_width);
    let style = style_of(tree, child);
    let (margin_left, margin_right) = column_definite_margins(&style, column_width);
    let margins = [margin_left.unwrap_or(0.0), margin_right.unwrap_or(0.0)];
    let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
    let clear = style.clear();
    // An `auto` width fills the room the floats leave, held to the limits
    // block flow holds it to, as it fills the column; any other width is the
    // one the box has in the column.
    let stretches = inputs.known_dimensions.width.is_some();
    // A box `justify-self` places at a position fits its content to that room.
    let fits = stretches && crate::layout::dispatch::block_flow::justify_fits_content(tree, child);
    let at_width = |width: f32| {
        let mut input = inputs;
        input.known_dimensions.width = Some(width);
        input.available_space.width = AvailableSpace::Definite(width);
        input
    };
    let placed = root.find_box_slot(
        run.next - run.start + margin_top,
        margins,
        direction,
        clear,
        |probe| match probe {
            BoxProbe::Width { stretch } => {
                if stretches {
                    let stretch = if fits {
                        column_fit_content_width(
                            tree,
                            child,
                            column_width,
                            inputs.parent_size.height,
                            stretch.max(0.0),
                        )
                    } else {
                        stretch
                    };
                    crate::layout::dispatch::block_flow::clamp_child_width(
                        tree,
                        NodeId::from(child),
                        LayoutInput {
                            parent_size: Size {
                                width: Some(column_width),
                                ..inputs.parent_size
                            },
                            ..inputs
                        },
                        stretch.max(0.0),
                    )
                } else {
                    width
                }
            }
            BoxProbe::Height { width, .. } => {
                let mut input = at_width(width);
                input.run_mode = RunMode::ComputeSize;
                tree.compute_child_layout(NodeId::from(child), input)
                    .size
                    .height
            }
        },
    );
    let slot = placed.slot;
    // Auto margins share the room the box leaves, and otherwise a
    // right-to-left column puts a narrower box at the right edge of the room.
    // The room keeps the margin on the trailing side, as block flow keeps it.
    let (area_start, area_width) = placed.stretch_room(direction);
    let free = (area_width - placed.width).max(0.0);
    let x = area_start
        + match (margin_left, margin_right) {
            (None, None) => free / 2.0,
            (None, Some(_)) => free,
            (Some(_), None) => 0.0,
            // `justify-self` places a box whose margins are not auto in the
            // room the floats leave.
            (Some(_), Some(_)) => {
                crate::layout::dispatch::block_flow::justified_offset(tree, child, rtl, free)
                    .unwrap_or(if rtl { free } else { 0.0 })
            }
        };
    let top = run.start + slot.y - margin_top;
    // Below some of the floats, less of the column is left.
    let mut input = at_width(placed.width);
    if let AvailableSpace::Definite(height) = input.available_space.height {
        input.available_space.height =
            AvailableSpace::Definite((height - (top - run.next)).max(0.0));
    }
    let output = tree.compute_child_layout(NodeId::from(child), input);
    AfterColumnFloats {
        output,
        top,
        x: Some(x),
    }
}

/// Whether `child`, `needed` high in its column, leaves the line of floats
/// before it open: the white space between two floats, or an empty block, has
/// no block size and clears nothing, so a float after it is no lower than the
/// floats before it (CSS 2, 9.5.1).
fn keeps_float_line(tree: &LayoutSession<'_>, child: usize, needed: f32) -> bool {
    needed == 0.0 && style_of(tree, child).clear() == Clear::None
}

/// The block size the measured children of a column container take one below
/// the other in a column, added one at a time: floats that share a line count
/// once, and the in-flow blocks after floats start beside them (CSS 2, 9.5).
#[derive(Default)]
struct ColumnStack {
    total: f32,
    /// The floats of the last children, when they are floats.
    line: Option<FloatLine>,
    /// The floats the last in-flow blocks flowed beside.
    run: Option<ColumnFloatRun>,
}

impl ColumnStack {
    /// Add `float`, `needed` high, in a column of `column_width`. Returns
    /// where its top margin starts.
    fn float(&mut self, float: ColumnFloat, needed: f32, column_width: f32) -> f32 {
        let mut floats = match (self.line.take(), self.run.take()) {
            (Some(line), _) => line,
            (None, Some(run)) => run.into_line(),
            (None, None) => FloatLine::at(0, self.total),
        };
        let spot = floats.place(float, needed, column_width);
        self.total = self.total.max(spot.top + needed);
        floats.push(float, needed, spot, column_width);
        self.line = Some(floats);
        spot.top
    }

    /// The floats an in-flow block added next starts beside, if it starts
    /// above the lowest of them.
    fn beside(&mut self) -> Option<&ColumnFloatRun> {
        if self.run.is_none() {
            self.run = self.line.as_ref().map(ColumnFloatRun::of);
        }
        self.run
            .as_ref()
            .filter(|run| run.next + LINE_EPSILON < run.bottom)
    }

    /// Add an in-flow block `needed` high, which starts beside the floats of
    /// [`Self::beside`] when `beside` is set and below them otherwise.
    /// `keeps_line` says whether a float after it may still join the line of
    /// the floats before it. Returns where it starts.
    fn block(&mut self, needed: f32, beside: bool, keeps_line: bool) -> f32 {
        let top = match self.run.take() {
            Some(mut run) if beside => {
                let top = run.next;
                run.next += needed;
                self.total = self.total.max(run.next);
                self.run = Some(run);
                top
            }
            run => {
                let top = run.map_or(self.total, |run| self.total.max(run.bottom));
                self.total = top + needed;
                top
            }
        };
        if !keeps_line {
            self.line = None;
        }
        top
    }

    /// The block size of all the children added.
    fn height(&self) -> f32 {
        self.run
            .as_ref()
            .map_or(self.total, |run| self.total.max(run.bottom))
    }
}

/// Whether `child` is a box with no lines that a column end slices wherever
/// it falls (CSS Fragmentation 3, 4.4), with no margins to keep with it. The
/// columns here place a sliced box from its border box, so one with block
/// margins goes whole to a column. In the columns between spanners, where
/// the stream of boxes with no lines does not reach, a flex or grid
/// container `height` tall, as just laid out in a column, is sliced the
/// same way when it can be (see [`lineless::slices_like_empty_box`]).
fn slices_at_column_end(
    tree: &LayoutSession<'_>,
    child: usize,
    height: f32,
    spanned: bool,
) -> bool {
    let margin = tree.nodes[child].layout.margin;
    margin.top == 0.0
        && margin.bottom == 0.0
        && (lineless::is_sized_leaf_below_floats(tree, child)
            || spanned && lineless::slices_like_empty_box(tree, child, height, true))
        && lineless::slices_sized_leaf(tree, child)
}

/// A measured child of a column container where it stands in one column:
/// its top and bottom, and the extents of its lines, between which a column
/// may end, when it is a paragraph.
#[derive(Clone)]
struct StackedChild {
    top: f32,
    bottom: f32,
    lines: Vec<(f32, f32)>,
    /// Whether a column may end anywhere in it, as in a box with no lines
    /// that the column ends slice.
    sliced: bool,
    /// Where below the top of a sliced box a column end must not fall,
    /// which moves the box to the next column instead (see
    /// [`lineless::starting_edges`]).
    edges: Vec<(f32, f32, bool)>,
    /// The block extents of the sliced box and of the boxes inside it, from
    /// its top (see [`lineless::box_extents`]).
    extents: Vec<(f32, f32)>,
    /// How far down the stack the boxes inside a sliced box reach, past its
    /// bottom where they overflow it: they continue in the columns after
    /// it, while the boxes after it follow its bottom.
    reach: f32,
    /// Whether a column break right before it is avoided (CSS Fragmentation
    /// 3, 3.2), which moves the column end up to an earlier break.
    avoid_before: bool,
}

impl StackedChild {
    /// A child that goes whole into one column.
    fn atomic(top: f32, needed: f32) -> Self {
        Self {
            top,
            bottom: top + needed,
            lines: Vec::new(),
            sliced: false,
            edges: Vec::new(),
            extents: Vec::new(),
            reach: top + needed,
            avoid_before: false,
        }
    }

    /// A box with no lines that a column end cuts wherever it falls.
    fn sliced(top: f32, needed: f32) -> Self {
        Self {
            sliced: true,
            ..Self::atomic(top, needed)
        }
    }

    /// The sliced box with the boxes inside it reaching `reach` below its
    /// top.
    fn reaching(self, reach: f32) -> Self {
        Self {
            reach: self.reach.max(self.top + reach),
            ..self
        }
    }

    /// The sliced box with the starting edges of `child` (see
    /// [`lineless::starting_edges`]), laid out `height` tall in columns of
    /// `column_width`, which starts `margin_top` below its top.
    fn with_starting_edges(
        self,
        tree: &LayoutSession<'_>,
        child: usize,
        (column_width, margin_top, height): (f32, f32, f32),
    ) -> Self {
        // Both lists measure from the border box.
        let edges: Vec<_> = lineless::starting_edges(tree, child, column_width)
            .into_iter()
            .map(|(from, to, closed)| (from + margin_top, to + margin_top, closed))
            .collect();
        let extents = if edges.is_empty() {
            Vec::new()
        } else {
            lineless::box_extents(tree, child, height)
                .into_iter()
                .map(|(start, end)| (start + margin_top, end + margin_top))
                .collect()
        };
        Self {
            edges,
            extents,
            ..self
        }
    }

    /// `child`, `needed` high with its top margin `margin_top`, at `top`.
    fn of(tree: &LayoutSession<'_>, child: usize, top: f32, margin_top: f32, needed: f32) -> Self {
        let layout = tree.nodes[child].layout;
        let content = top + margin_top + layout.border.top + layout.padding.top;
        let lines = tree.nodes[child]
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .map(|lines| {
                lines
                    .lines
                    .iter()
                    .map(|line| {
                        let start = content + line.block_offset();
                        (start, start + line.block_size())
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            lines,
            ..Self::atomic(top, needed)
        }
    }
}

/// How `children` fill `count` columns `height` tall: whether they fit, and
/// how tall the tallest column is. A column ends before a line or a child
/// that would reach past its end, unless the line or the child starts it.
/// A break between the lines of a paragraph leaves at least `orphans` of
/// them before it and `widows` after it where the paragraph has that many,
/// and goes before the whole paragraph when it cannot.
fn fill_stacked_columns(
    children: &[StackedChild],
    count: usize,
    height: f32,
    breaks: (usize, usize),
) -> (bool, f32) {
    let (fits, used, _) = fill_stacked_columns_short(children, count, height, breaks);
    (fits, used)
}

/// [`fill_stacked_columns`], with how much taller columns would let the
/// first sliced box that a column end in its starting edges moved to the
/// next column (see [`lineless::starting_edges`]) reach less past the end of
/// that column: the least amount by which it, or a box inside it, does.
fn fill_stacked_columns_short(
    children: &[StackedChild],
    count: usize,
    height: f32,
    breaks: (usize, usize),
) -> (bool, f32, Option<f32>) {
    fill_stacked(children, count, height, breaks, &mut Vec::new())
}

/// The entries of `children` that a column starts at, in columns of
/// `height`, because the column end before the next entry is avoided: the
/// column ends before them instead (see [`StackedChild::avoid_before`]).
fn avoided_column_starts(
    children: &[StackedChild],
    count: usize,
    height: f32,
    breaks: (usize, usize),
) -> Vec<usize> {
    let mut starts = Vec::new();
    fill_stacked(children, count, height, breaks, &mut starts);
    starts
}

/// [`fill_stacked_columns_short`], recording in `starts` the entries a
/// column starts at because the break after them is avoided.
fn fill_stacked(
    children: &[StackedChild],
    count: usize,
    height: f32,
    (orphans, widows): (usize, usize),
    starts: &mut Vec<usize>,
) -> (bool, f32, Option<f32>) {
    let mut shortage: Option<f32> = None;
    let mut column = 0;
    let mut offset = 0.0f32;
    let mut used = 0.0f32;
    let overflows = |start: f32, end: f32, offset: f32| {
        end - offset > height + LINE_EPSILON && start - offset > LINE_EPSILON
    };
    // The entry the current column starts at, and how much of the columns
    // the entries before each one used.
    let mut first = 0;
    let mut used_before = Vec::with_capacity(children.len());
    let mut index = 0;
    while let Some(child) = children.get(index) {
        used_before.truncate(index);
        used_before.push(used);
        index += 1;
        let lines = &child.lines;
        if child.sliced {
            // A column that the box starts past the end of ends before it;
            // any other ends where it does, inside the box.
            if child.top - offset > LINE_EPSILON && child.top - offset >= height - LINE_EPSILON {
                column += 1;
                first = index - 1;
                offset = child.top;
            }
            // A column end in the starting edges of the box moves it whole
            // to the next column.
            if child.top - offset > LINE_EPSILON
                && child.bottom - offset > height + LINE_EPSILON
                && lineless::cuts_starting_edge(&child.edges, offset + height - child.top)
            {
                // Where that moves it into the last column, the columns grow
                // by the least amount a box in it reaches past the end of
                // that column, as Chromium's do.
                if shortage.is_none() && column + 2 == count {
                    shortage = child
                        .extents
                        .iter()
                        .filter(|&&(top, _)| top < height - LINE_EPSILON)
                        .map(|&(_, bottom)| bottom - height)
                        .filter(|&past| past > LINE_EPSILON)
                        .reduce(f32::min);
                }
                if column + 1 >= count {
                    return (false, used.max(height), shortage);
                }
                column += 1;
                first = index - 1;
                offset = child.top;
            }
            while child.bottom - offset > height + LINE_EPSILON {
                // Past the last column, or at an offset that a column no
                // longer moves, the box cannot fit.
                let next = offset + height;
                if column + 1 >= count || next <= offset {
                    return (false, used.max(height), shortage);
                }
                used = used.max(height);
                column += 1;
                first = index - 1;
                offset = next;
            }
            used = used.max(child.bottom - offset);
            // What overflows the box goes on in the columns after the one
            // that holds its end.
            let mut at = (column, offset);
            while child.reach - at.1 > height + LINE_EPSILON {
                let next = at.1 + height;
                if at.0 + 1 >= count || next <= at.1 {
                    return (false, used.max(height), shortage);
                }
                used = used.max(height);
                at = (at.0 + 1, next);
            }
            used = used.max(child.reach - at.1);
            continue;
        }
        if lines.is_empty() {
            if overflows(child.top, child.bottom, offset) {
                // A column end that is avoided here moves up to the last
                // break in the column that is not, and the columns grow
                // where there is none, as in Chromium.
                if child.avoid_before {
                    let Some(at) = moved_up_column_start(children, first, index - 1, offset) else {
                        return (false, used.max(height), shortage);
                    };
                    starts.push(at);
                    used = used_before[at].max(children[at].top - offset);
                    column += 1;
                    offset = children[at].top;
                    first = at;
                    index = at;
                    continue;
                }
                column += 1;
                offset = child.top;
                first = index - 1;
            }
            used = used.max(child.bottom - offset);
            continue;
        }
        // The first line of the piece of the paragraph in this column.
        let mut piece = 0;
        let mut line = 0;
        // Whether the column end moved up to an earlier box instead.
        let mut moved_up = false;
        while line < lines.len() {
            let (start, end) = lines[line];
            if !overflows(start, end, offset) {
                used = used.max(end - offset);
                line += 1;
                continue;
            }
            // Move the break up to where it keeps the orphans and widows.
            let mut at = line;
            while at > piece && (at - piece < orphans || lines.len() - at < widows) {
                at -= 1;
            }
            // A break that keeps no line of the piece here goes before it,
            // unless the piece starts the column.
            if at == piece && lines[piece].0 - offset <= LINE_EPSILON {
                at = line;
            }
            // One before the box that is avoided moves up as before a box
            // with no lines.
            if at == 0 && child.avoid_before {
                let Some(earlier) = moved_up_column_start(children, first, index - 1, offset)
                else {
                    return (false, used.max(height), shortage);
                };
                starts.push(earlier);
                used = used_before[earlier].max(children[earlier].top - offset);
                column += 1;
                offset = children[earlier].top;
                first = earlier;
                index = earlier;
                moved_up = true;
                break;
            }
            column += 1;
            first = index - 1;
            offset = lines[at].0;
            piece = at;
            line = at;
        }
        if moved_up {
            continue;
        }
        // The edges and margin below the last line.
        used = used.max(child.bottom - offset);
    }
    (column < count, used, shortage)
}

/// The entry of `children` that the next column starts at where the column
/// end before `children[at]`, in the column that starts at `first` and at
/// `offset`, is avoided: the last one after `first` that the column end may
/// come before, with the floats right before it, which go with it. `None`
/// where there is none.
fn moved_up_column_start(
    children: &[StackedChild],
    first: usize,
    at: usize,
    offset: f32,
) -> Option<usize> {
    (first + 1..at).rev().find_map(|candidate| {
        let entry = &children[candidate];
        if entry.avoid_before || entry.top - offset <= LINE_EPSILON {
            return None;
        }
        // The floats right before the box go to the next column with it.
        let mut start = candidate;
        while start > first + 1 && (children[start - 1].top - entry.top).abs() <= LINE_EPSILON {
            start -= 1;
        }
        (!children[start].avoid_before).then_some(start)
    })
}

/// The absolutely positioned boxes inside `children` that the columns of
/// `container` hold, each child at its offset in `tops` in one column: for
/// each box, its offset in that column and whether it is monolithic. The
/// boxes inside a box that is not rendered, inside monolithic content or
/// inside a column container of their own are not broken by these columns.
fn out_of_flow_boxes(
    tree: &LayoutSession<'_>,
    container: usize,
    children: &[usize],
    tops: &[Option<f32>],
) -> Vec<(usize, f32, bool)> {
    let cascade = tree.style_views.cascade();
    let mut boxes = Vec::new();
    for (&child, &top) in children.iter().zip(tops) {
        let (Some(top), Some(origin)) = (top, tree.layout_origin_of(child)) else {
            continue;
        };
        // Boxes inside monolithic content or a nested column container stay
        // in it, whether that content is the child or lies deeper.
        if tree.nodes[child].is_multicol_container()
            || column_line_boxes::is_monolithic(tree, cascade, child)
        {
            continue;
        }
        let mut pending = tree.nodes[child].children.clone();
        while let Some(node) = pending.pop() {
            let element = &tree.nodes[node];
            if element.kind() != NodeKind::Element || element.is_display_none() {
                continue;
            }
            let monolithic = column_line_boxes::is_monolithic(tree, cascade, node);
            if !monolithic && !element.is_multicol_container() {
                pending.extend_from_slice(&element.children);
            }
            if element.layout_position() != Position::Absolute
                || element.fixed_position
                || !column_line_boxes::in_columns(tree, container, node)
            {
                continue;
            }
            if let Some(at) = tree.layout_origin_of(node) {
                boxes.push((node, top + at.y - origin.y, monolithic));
            }
        }
    }
    boxes
}

/// The height of `count` balanced columns that hold the positioned `boxes`
/// (see [`out_of_flow_boxes`]) as well as content in flow that needs
/// `in_flow`. A box that breaks is taken to continue the flow of the column
/// it starts in, and a monolithic one to start a column where the columns of
/// each step put it. Each step grows the columns to the height a box that
/// does not fit needs, or by the least that keeps one of the lines a column
/// end crosses in its column, as Chromium's balancer does with the shortage
/// of space; the last of a few steps takes the height the box needs.
fn out_of_flow_floor(
    tree: &LayoutSession<'_>,
    boxes: &[(usize, f32, bool)],
    in_flow: f32,
    count: usize,
) -> f32 {
    let mut height = in_flow;
    for step in 0..OUT_OF_FLOW_STEPS {
        let mut needed = None;
        for &(node, y, monolithic) in boxes {
            let mut layout = tree.nodes[node].layout;
            let mut shortage = f32::INFINITY;
            if count > 1
                && let Some(moves) = column_lines::line_moves(tree, node, y, height, None)
            {
                layout = moves.moved(layout);
                shortage = moves.shortage();
            }
            let need = column_line_boxes::out_of_flow_need(
                y,
                0,
                column_line_boxes::out_of_flow_extent(tree.style_views.cascade(), node, layout),
                monolithic,
                if monolithic { height } else { f32::INFINITY },
                count,
            );
            if need > height + LINE_EPSILON {
                needed = Some(out_of_flow_step(step, needed, need, height + shortage));
            }
        }
        let Some(needed) = needed else { break };
        height = needed;
    }
    height
}

/// Whether the box in flow `child` breaks between its lines in balanced
/// columns: a plain paragraph, not a float and not monolithic content.
fn breaks_between_lines(tree: &LayoutSession<'_>, child: usize) -> bool {
    can_balance_atomic_paragraph(tree, child, BlockEdges::Refused)
        && !is_floated(tree, child)
        && !column_line_boxes::is_monolithic(tree, tree.style_views.cascade(), child)
}

/// How many times the columns grow for the positioned boxes in them.
pub(super) const OUT_OF_FLOW_STEPS: usize = 16;

/// The height the columns grow to at `step`, given the height `needed` for
/// the boxes seen so far and a box that `needs` more than the columns have:
/// by the least that keeps a line in its column, `shortened`, and to the
/// least any box needs, but at the last step to what every box needs, so
/// that the search ends with all of them held.
pub(super) fn out_of_flow_step(
    step: usize,
    needed: Option<f32>,
    needs: f32,
    shortened: f32,
) -> f32 {
    if step + 1 == OUT_OF_FLOW_STEPS {
        needed.map_or(needs, |needed| needed.max(needs))
    } else {
        needed
            .map_or(needs, |needed| needed.min(needs))
            .min(shortened)
    }
}

/// The height of `count` balanced columns holding `children`, which take
/// `total` in one column: the lowest that fits them all, found to within
/// a thousandth of a pixel or the precision of the heights.
fn balanced_stack_height(
    children: &[StackedChild],
    count: usize,
    total: f32,
    breaks: (usize, usize),
) -> f32 {
    // What overflows a sliced box counts as content, as in Chromium.
    let total = children
        .iter()
        .filter(|child| child.reach > child.bottom + LINE_EPSILON)
        .map(|child| child.reach)
        .fold(total, f32::max);
    let (mut low, mut high) = (total / count.max(1) as f32, total);
    // Where a column end in the starting edges of a sliced box moves it to
    // the next column, the columns grow by the shortage that reports, as
    // Chromium's balancer grows them, before the search below.
    for _ in 0..8 {
        let (fits, used, shortage) = fill_stacked_columns_short(children, count, low, breaks);
        if fits {
            return used;
        }
        match shortage {
            Some(shortage) if low + shortage < high => low += shortage,
            _ => break,
        }
    }
    loop {
        let middle = (low + high) / 2.0;
        // Tall columns can have no float between the bounds to try.
        if high - low <= 0.001 || middle <= low || middle >= high {
            break;
        }
        if fill_stacked_columns(children, count, middle, breaks).0 {
            high = middle;
        } else {
            low = middle;
        }
    }
    fill_stacked_columns(children, count, high, breaks).1
}

#[allow(clippy::too_many_arguments)]
fn layout_column_group(
    tree: &mut LayoutSession<'_>,
    index: usize,
    children: &[usize],
    source_order: usize,
    container_fragment: usize,
    mut context: FragmentationContext,
    border_box_size: Size<f32>,
    content_origin: Point<f32>,
    block_end_inset: f32,
    retain_group: bool,
    bounded_by_maximum: bool,
) -> f32 {
    let fallback_height = border_box_size.height;
    // Definite-height columns place block children sequentially. For
    // auto-height columns, the selected fill mode controls balancing below.
    let mut fragment_height = context.available_height;
    // Balanced columns are as tall as their content needs, up to the
    // container's height (CSS Multi-column 1, 8.1). Columns with floats
    // among their children, and columns that only a maximum height bounds,
    // are measured as if the container's height were auto, and fill the
    // container's height only when that is not enough.
    let definite_balance = fragment_height.filter(|_| {
        context.column_fill != ColumnFillValue::Auto
            && tree.context.fragmentation_stack.len() <= 1
            && (bounded_by_maximum || children.iter().any(|&child| is_floated(tree, child)))
            && !multicol_has_nested_descendant(tree, index)
    });
    if definite_balance.is_some() {
        fragment_height = None;
    }
    let mut column = 0usize;
    let mut cursor = 0.0f32;
    // The margin below the last box that `cursor` includes. The end of a
    // column truncates it (CSS Fragmentation 3, 5.2), so it does not make
    // the column taller.
    let mut trailing = 0.0f32;
    let mut maximum = 0.0f32;
    // For balance-filled auto-height multicol containers, measure block
    // children once before placing them. This gives the simple balancing pass
    // a target height; measuring against the current column would otherwise
    // keep every child in the first column and leave the container taller
    // than necessary.
    // Paragraphs in definite-height columns are placed by the same planner,
    // so that a paragraph broken between columns hands its end to the next.
    let mut definite_paragraphs = fragment_height.is_some()
        && tree.context.fragmentation_stack.len() <= 1
        && multicol_has_only_paragraph_children(
            tree,
            index,
            context.column_fill != ColumnFillValue::Auto,
        )
        && !multicol_has_nested_descendant(tree, index);
    // The paragraph of a chain of plain wrappers balances in a container with
    // a definite height too: its lines need only as much of the height as
    // they take, so the columns do not run to the container's height.
    let definite_chain = !definite_paragraphs
        && fragment_height.is_some()
        && context.column_fill != ColumnFillValue::Auto
        && tree.context.fragmentation_stack.len() <= 1
        && (multicol_has_plain_paragraph_chain(tree, index)
            || multicol_has_one_wrapped_paragraph(tree, index))
        && !multicol_has_nested_descendant(tree, index);
    // The measured children laid out with their lines beside the floats
    // before them.
    let mut measured_beside: Vec<bool> = Vec::new();
    // The height of balanced columns that the positioned boxes in them need,
    // when it is more than the content in flow needs.
    let mut out_of_flow_height = None;
    // The content in flow divided among the columns, margins and all: the
    // least height of balanced columns, even where a column end would
    // truncate a margin of it.
    let mut divided_stream = 0.0f32;
    // The children that balanced columns start at because the column end
    // after the box before them is avoided (see `avoided_column_starts`).
    let mut avoided_starts = std::collections::BTreeSet::new();
    // Rows of columns between spanners keep the heights their content in
    // flow gives them.
    let spanned = flow_children(tree, index)
        .into_iter()
        .any(|child| spanning::is_spanner(tree, child));
    let auto_measurements = if (context.column_fill != ColumnFillValue::Auto
        && fragment_height.is_none()
        && !multicol_has_nested_descendant(tree, index))
        || definite_paragraphs
        || definite_chain
    {
        let mut measurements = Vec::with_capacity(children.len());
        let mut stack = ColumnStack::default();
        // Where each child stands in one column, for the columns to divide.
        let mut stacked = Vec::new();
        // The block offset of each child in flow in one column.
        let mut tops = vec![None; children.len()];
        // The child of each entry of `stacked`.
        let mut stacked_children = Vec::new();
        // Whether a float floats in the columns.
        let mut floats_in_columns = false;
        measured_beside = vec![false; children.len()];
        for (local_order, &child) in children.iter().enumerate() {
            let child_inputs = column_child_layout_input(
                tree,
                child,
                context.column_width,
                context.available_height,
                AvailableSpace::MaxContent,
            );
            // A direct text child is measured again against the column
            // width instead of reusing a size cached for another width.
            if matches!(tree.nodes[child].data, NodeData::Text(_)) {
                tree.nodes[child].cache.clear();
            }
            let (mut output, layout, margin_top, margin_bottom) =
                lay_out_column_child(tree, index, child, child_inputs, context.column_width);
            let mut needed = margin_top + output.size.height + margin_bottom;
            if let Some(float) =
                ColumnFloat::of(tree, child, context.column_width, output.size.width)
            {
                floats_in_columns = true;
                let top = stack.float(float, needed, context.column_width);
                tops[local_order] = Some(top + margin_top);
                stacked_children.push(local_order);
                stacked.push(StackedChild::atomic(top, needed));
            } else if !(matches!(tree.nodes[child].data, NodeData::Text(_)) && needed == 0.0
                || tree.nodes[child].layout_position() == Position::Absolute)
            {
                // A block after floats is measured with its lines beside them.
                let clear = style_of(tree, child).clear();
                // The room above a box that moved below some of the floats.
                let mut skipped = 0.0;
                let kind = BesideFloats::of(tree, index, child);
                let beside = match (kind, stack.beside().filter(|run| !run.clears(clear))) {
                    (Some(kind), Some(run)) => {
                        let after = layout_after_column_floats(
                            tree,
                            kind,
                            child,
                            collapsing_through(tree, index, child, child_inputs),
                            run,
                            context.column_width,
                            context.rtl,
                            margin_top,
                            output.size.width,
                        );
                        skipped = after.top - run.next;
                        output = after.output;
                        needed = margin_top + output.size.height + margin_bottom;
                        measured_beside[local_order] = true;
                        true
                    }
                    _ => false,
                };
                let top = stack.block(
                    skipped + needed,
                    beside,
                    keeps_float_line(tree, child, skipped + needed),
                ) + skipped;
                tops[local_order] = Some(top + margin_top);
                stacked_children.push(local_order);
                // Only the lines that flow beside floats break between
                // columns where they are, and a box with no lines breaks
                // where a column ends; any other block goes whole.
                stacked.push(if beside && splits_beside_floats(tree, child, kind) {
                    StackedChild::of(tree, child, top, margin_top, needed)
                } else if !beside && slices_at_column_end(tree, child, output.size.height, spanned)
                {
                    StackedChild::sliced(top, needed)
                        .reaching(
                            margin_top + lineless::sliced_reach(tree, child, output.size.height),
                        )
                        .with_starting_edges(
                            tree,
                            child,
                            (context.column_width, margin_top, output.size.height),
                        )
                } else {
                    StackedChild::atomic(top, needed)
                });
            }
            measurements.push((child, output, layout, margin_top, margin_bottom, needed));
        }
        // Column ends move up past avoided breaks here only among floats,
        // which the paragraph planners do not lay out.
        if floats_in_columns {
            for (entry, &local_order) in stacked.iter_mut().zip(&stacked_children) {
                entry.avoid_before = avoids_break_before(tree, index, children, local_order);
            }
        }
        let total = stack.height();
        if fragment_height.is_none() {
            divided_stream = collapsed_stream(tree, &measurements, total)
                / context
                    .column_count
                    .saturating_sub(context.column_index)
                    .max(1) as f32;
        }
        // The tallest box sets the least height, without the margin below
        // it, which the end of its column truncates, unless it is a
        // monolithic float, whose margin box is whole.
        let largest = measurements
            .iter()
            .map(|entry| {
                if is_monolithic_float(tree, entry.0) {
                    entry.5
                } else {
                    entry.5 - entry.4
                }
            })
            .fold(0.0, f32::max);
        // Columns that may fill the container's height instead are measured
        // as placed, so that what does not fit goes to overflow columns.
        let breaks_inside = measured_beside.contains(&true)
            || stacked
                .iter()
                .any(|stacked| stacked.sliced || stacked.avoid_before)
            || definite_balance.is_some();
        let target = if breaks_inside && fragment_height.is_none() {
            // Lines beside floats break between columns where they are, and
            // boxes with no lines where the columns end, so the columns are
            // as tall as the lowest height that fits them all.
            balanced_stack_height(
                &stacked,
                context.column_count,
                total,
                (context.orphans.max(1), context.widows.max(1)),
            )
        } else {
            (total / context.column_count as f32).max(largest)
        };
        // Balanced columns also hold the positioned boxes whose containing
        // block they hold, which can make them taller than the content in
        // flow needs, its paragraphs broken between their lines.
        let boxes = if (retain_group || bounded_by_maximum)
            && fragment_height.is_none()
            && (definite_balance.is_none() || bounded_by_maximum)
            && !spanned
        {
            out_of_flow_boxes(tree, index, children, &tops)
        } else {
            Vec::new()
        };
        let floor = (!boxes.is_empty())
            .then(|| {
                let in_flow = if breaks_inside {
                    target
                } else {
                    let lined: Vec<StackedChild> = stacked
                        .iter()
                        .zip(&stacked_children)
                        .map(|(entry, &child)| match tops[child] {
                            Some(top)
                                if entry.lines.is_empty()
                                    && !entry.sliced
                                    && breaks_between_lines(tree, children[child]) =>
                            {
                                StackedChild::of(
                                    tree,
                                    children[child],
                                    entry.top,
                                    top - entry.top,
                                    entry.bottom - entry.top,
                                )
                            }
                            _ => entry.clone(),
                        })
                        .collect();
                    balanced_stack_height(
                        &lined,
                        context.column_count,
                        total,
                        (context.orphans.max(1), context.widows.max(1)),
                    )
                };
                let floor = out_of_flow_floor(tree, &boxes, in_flow, context.column_count);
                (floor > in_flow + LINE_EPSILON).then_some(floor)
            })
            .flatten();
        if let Some(floor) = floor {
            // Under a maximum height, they are no taller than it allows.
            out_of_flow_height = Some(definite_balance.map_or(floor, |height| floor.min(height)));
        }
        if breaks_inside && stacked.iter().any(|entry| entry.avoid_before) {
            let breaks = (context.orphans.max(1), context.widows.max(1));
            avoided_starts = avoided_column_starts(&stacked, context.column_count, target, breaks)
                .into_iter()
                .map(|at| stacked_children[at])
                .collect();
        }
        Some((measurements, target))
    } else {
        None
    };
    // Columns that the positioned boxes make taller are filled in turn at
    // the height those need, as the columns of a container of that height
    // with `column-fill: auto` are.
    if let Some(height) = out_of_flow_height {
        fragment_height = Some(height);
        context = FragmentationContext {
            available_height: Some(height),
            column_fill: ColumnFillValue::Auto,
            ..context
        };
        if let Some(active) = tree.context.fragmentation_stack.last_mut() {
            *active = context;
        }
        definite_paragraphs = multicol_has_only_paragraph_children(tree, index, false);
        if !definite_paragraphs {
            measured_beside.fill(false);
        }
    }
    let auto_measurements =
        auto_measurements.filter(|_| out_of_flow_height.is_none() || definite_paragraphs);
    // Content that needs more than the container's height fills it, as in
    // columns that do not balance, and goes on in overflow columns.
    let auto_measurements = match (definite_balance, auto_measurements) {
        (Some(height), Some((_, target))) if target > height + LINE_EPSILON => {
            fragment_height = Some(height);
            measured_beside.fill(false);
            divided_stream = 0.0;
            None
        }
        (_, measurements) => measurements,
    };
    // One ordinary paragraph can break inside its lines. Measuring its whole
    // block as an atomic item would keep the container at the unbroken height
    // while the inline post-pass already assigns lines to several columns.
    // The planners place lines and boxes in whole columns; none of them
    // narrows lines beside a float.
    let floats_narrow_lines = measured_beside.contains(&true);
    let group_balance = auto_measurements
        .as_ref()
        .filter(|_| !floats_narrow_lines)
        .and_then(|(entries, _)| match fragment_height {
            Some(height) => paragraph_group::fill_definite(tree, entries, context, height),
            None => paragraph_group::balance(tree, entries, context),
        });
    let paragraph_balance = auto_measurements
        .as_ref()
        .filter(|_| !floats_narrow_lines)
        .and_then(|(entries, _)| {
            if fragment_height.is_some() && !definite_chain {
                return None;
            }
            let mut boxes = entries.iter().filter(|(child, output, _, _, _, _)| {
                tree.nodes[*child].kind() != NodeKind::Text
                    || output.size.height != 0.0
                    || tree.nodes[*child].ifc.is_some()
            });
            let (child, _, _, _, _, _) = boxes.next()?;
            if boxes.next().is_some() {
                return None;
            }
            // A paragraph below plain wrappers is balanced like one of the
            // container's own.
            let leaf = if tree.nodes[*child].ifc.is_some() {
                *child
            } else if tree.nodes[*child].paints_background_color {
                painted_wrapper_leaf(tree, *child)?
            } else {
                plain_paragraph_chain_leaf(tree, *child)?
            };
            if !can_balance_atomic_paragraph(tree, leaf, BlockEdges::Refused) {
                return None;
            }
            // The orphans and widows that break the lines are the
            // paragraph's own, which may differ from the container's.
            let context = FragmentationContext {
                orphans: tree.nodes[leaf].paragraph_orphans.max(1),
                widows: tree.nodes[leaf].paragraph_widows.max(1),
                ..context
            };
            let lines = tree.nodes[leaf].ifc.as_ref()?.lines.as_ref()?;
            let (fragments, height) = root_column_fragments(lines, context);
            // Lines that need all of a definite height, or more, fill the
            // columns in turn, and those past the last column go on in
            // overflow columns beside it. The pieces still stand at the tops
            // of their columns, inside the container's box, as a paragraph of
            // the container's own does: placing the chain as one block in
            // turn would leave its lines at their offsets in one column, past
            // the container's box, and print would give them pages of their
            // own.
            let (first, last) = (lines.lines.first()?, lines.lines.last()?);
            let stacked = last.block_offset() + last.block_size() - first.block_offset();
            (fragments.len() > 1).then_some(ParagraphBalance {
                child: *child,
                leaf,
                fragments,
                height,
                stacked,
            })
        });
    let mut avoid_column_break_after_previous = false;
    let mut occupied = std::collections::BTreeSet::new();
    // The line of floats the last child belongs to, if it is a float.
    let mut float_line: Option<FloatLine> = None;
    // The floats the in-flow blocks after them flow beside.
    let mut float_run: Option<ColumnFloatRun> = None;
    for (local_order, &child) in children.iter().enumerate() {
        let order = source_order + local_order;
        let measured = auto_measurements
            .as_ref()
            .and_then(|(entries, _)| entries.get(local_order));
        let (mut child_output, mut child_layout, margin_top, margin_bottom, needed) =
            if let Some((_, output, layout, margin_top, margin_bottom, needed)) = measured {
                (
                    output.clone(),
                    *layout,
                    *margin_top,
                    *margin_bottom,
                    *needed,
                )
            } else {
                let child_height = match fragment_height {
                    Some(height) => AvailableSpace::Definite((height - cursor).max(0.0)),
                    None => AvailableSpace::MaxContent,
                };
                let child_inputs = column_child_layout_input(
                    tree,
                    child,
                    context.column_width,
                    context.available_height,
                    child_height,
                );

                // A direct text child is measured again against the column
                // width instead of reusing a size cached for another width.
                if matches!(tree.nodes[child].data, NodeData::Text(_)) {
                    tree.nodes[child].cache.clear();
                }
                let (output, layout, margin_top, margin_bottom) =
                    lay_out_column_child(tree, index, child, child_inputs, context.column_width);
                if tree.fragment_tree.limit_exceeded {
                    return fallback_height;
                }
                refresh_nested_text_fragments(tree, child, context);
                let needed = margin_top + output.size.height + margin_bottom;
                (output, layout, margin_top, margin_bottom, needed)
            };
        let planned = group_balance
            .as_ref()
            .and_then(|group| group.placement_of(local_order));
        let planned = planned.as_ref();
        if let Some(placement) = planned {
            column = placement.first_column;
            cursor = placement.first_y - margin_top;
            child_output.size.height = placement.first_height;
        } else if let Some(balance) = &paragraph_balance
            && balance.child == child
        {
            child_output.size.height = balance.height;
        }
        let break_height =
            fragment_height.or_else(|| auto_measurements.as_ref().map(|(_, height)| *height));
        let avoid_column_break = avoid_column_break_after_previous
            || paragraph_group::avoids(tree.nodes[child].break_before)
            || avoids_break_before(tree, index, children, local_order);
        // A nested column container taller than the rest of this column
        // continues in the following ones. When nothing of it fits here, it
        // starts at the top of the next column instead.
        let mut continuation = None;
        if let Some(height) = fragment_height
            && measured.is_none()
            && planned.is_none()
        {
            continuation = plan_nested_continuation(
                tree,
                child,
                context,
                cursor,
                height,
                margin_top,
                child_output.size,
                !avoid_column_break,
            );
            // Running out of fragments while planning from here ends the
            // layout only if starting in the next column does not help, so
            // it is held back until that has been tried. A container that
            // fits a column whole needs no rows there, and moves below.
            let mut exhausted = std::mem::take(&mut tree.fragment_tree.limit_exceeded);
            let mut fits_next_column = false;
            if continuation.is_none()
                && cursor > 0.0
                && cursor + needed > height
                && !avoid_column_break
            {
                fits_next_column = needed <= height;
                let moved = plan_nested_continuation(
                    tree,
                    child,
                    context,
                    0.0,
                    height,
                    margin_top,
                    child_output.size,
                    false,
                );
                exhausted |= std::mem::take(&mut tree.fragment_tree.limit_exceeded);
                if let Some(plan) = moved {
                    maximum = maximum.max(cursor - trailing);
                    tree.fragment_tree
                        .record_break(crate::fragment::BreakToken {
                            node_id: index,
                            child_index: order,
                            line_index: 0,
                        });
                    column += 1;
                    cursor = 0.0;
                    trailing = 0.0;
                    continuation = Some(plan);
                }
            }
            if exhausted && continuation.is_none() && !fits_next_column {
                tree.fragment_tree.limit_exceeded = true;
                return fallback_height;
            }
        }
        if let Some(plan) = &continuation {
            child_output.size.height = plan.first_height;
        }
        // An in-flow block after floats starts where they do, and its lines
        // flow beside them (CSS 2, 9.5). One that cannot, or that would not
        // fit the column so, starts below them.
        let mut needed = needed;
        let mut beside_floats = None;
        // Where the border box of a box with a formatting context of its own
        // starts in the room beside the floats.
        let mut slot_x = None;
        // The room above it that a box placed below some of the floats skips.
        let mut skipped = 0.0;
        // Where the content of a paragraph whose lines go on in the next
        // columns starts in its column.
        let mut split_lines_at = None;
        // White space and boxes out of the flow take no room in it.
        let gap = matches!(tree.nodes[child].data, NodeData::Text(_)) && needed == 0.0
            || tree.nodes[child].layout_position() == Position::Absolute;
        let mut laid_beside = measured_beside.get(local_order).copied().unwrap_or(false);
        // Balanced columns end before a box where the column end after it
        // would be avoided. The box then starts the next column, so it does
        // not go beside the floats left in this one.
        let avoided_start = fragment_height.is_none() && avoided_starts.contains(&local_order);
        if !gap {
            let flows = (planned.is_none()
                && continuation.is_none()
                && group_balance.is_none()
                && paragraph_balance.is_none())
            .then(|| BesideFloats::of(tree, index, child))
            .flatten();
            if flows.is_some()
                && float_run.is_none()
                && let Some(line) = float_line.as_ref().filter(|line| line.column == column)
            {
                float_run = Some(ColumnFloatRun::of(line));
            }
            // A float after the blocks goes among the floats they flowed
            // beside, below the line the last of them ends on.
            if float_line.is_none()
                && is_floated(tree, child)
                && let Some(run) = float_run.take_if(|run| run.column == column)
            {
                let end = (cursor - trailing).max(run.end);
                cursor = cursor.max(run.bottom);
                trailing = cursor - end;
                float_line = Some(run.into_line());
            }
            if let Some(run) = float_run.take() {
                let mut kept = None;
                if let Some(kind) = flows
                    && !avoided_start
                    && run.column == column
                    && run.next + LINE_EPSILON < run.bottom
                    && !run.clears(style_of(tree, child).clear())
                {
                    let child_inputs = column_child_layout_input(
                        tree,
                        child,
                        context.column_width,
                        context.available_height,
                        match fragment_height.filter(|_| measured.is_none()) {
                            Some(height) => AvailableSpace::Definite((height - run.next).max(0.0)),
                            None => AvailableSpace::MaxContent,
                        },
                    );
                    let after = layout_after_column_floats(
                        tree,
                        kind,
                        child,
                        collapsing_through(tree, index, child, child_inputs),
                        &run,
                        context.column_width,
                        context.rtl,
                        margin_top,
                        child_output.size.width,
                    );
                    laid_beside = true;
                    let wrapped = margin_top + after.output.size.height + margin_bottom;
                    let content_top = splits_beside_floats(tree, child, Some(kind))
                        .then_some(after.top + margin_top)
                        .filter(|&content_top| {
                            break_height.is_some_and(|height| {
                                first_piece_fits(
                                    tree,
                                    child,
                                    content_top,
                                    height,
                                    tree.nodes[child].paragraph_orphans,
                                )
                            })
                        });
                    // A block at the top of a column stays there, and its
                    // lines past the column's end go to the next ones, as
                    // they would below no float. A paragraph whose first
                    // line fits the rest of its column breaks there too.
                    // Elsewhere a block fits as the column break below
                    // measures it.
                    if after.top <= 0.0
                        || content_top.is_some()
                        || break_height.is_none_or(|height| after.top + wrapped <= height)
                    {
                        split_lines_at = content_top;
                        refresh_nested_text_fragments(tree, child, context);
                        child_output = after.output;
                        needed = wrapped;
                        beside_floats = Some(after.top);
                        skipped = after.top - run.next;
                        slot_x = after.x;
                        kept = Some(ColumnFloatRun {
                            next: after.top + wrapped,
                            ..run
                        });
                    }
                }
                if kept.is_none() && run.column == column {
                    let end = (cursor - trailing).max(run.end);
                    cursor = cursor.max(run.bottom);
                    trailing = cursor - end;
                }
                float_run = kept;
            }
        }
        // A block laid out beside floats that it does not end up beside is
        // laid out again without them.
        if beside_floats.is_none() && laid_beside {
            tree.cache_clear_subtree(NodeId::from(child));
            let child_inputs = column_child_layout_input(
                tree,
                child,
                context.column_width,
                context.available_height,
                fragment_height
                    .filter(|_| measured.is_none())
                    .map_or(AvailableSpace::MaxContent, |height| {
                        AvailableSpace::Definite((height - cursor).max(0.0))
                    }),
            );
            child_output = tree.compute_child_layout(
                NodeId::from(child),
                collapsing_through(tree, index, child, child_inputs),
            );
            refresh_nested_text_fragments(tree, child, context);
            needed = margin_top + child_output.size.height + margin_bottom;
        }
        // A float goes beside the floats before it where it fits, instead of
        // below them like a block (CSS 2, 9.5.1).
        let column_float =
            ColumnFloat::of(tree, child, context.column_width, child_output.size.width);
        let mut beside = column_float.and_then(|float| {
            float_line
                .as_ref()
                .filter(|line| line.column == column && planned.is_none() && continuation.is_none())
                .map(|line| line.place(float, needed, context.column_width))
        });
        // Content past the last column of a container with a definite
        // height continues in overflow columns (CSS Multi-column 1, 8.2).
        let from = beside_floats.unwrap_or_else(|| beside.map_or(cursor, |spot| spot.top));
        // A box with no lines that reaches past the end of its column is cut
        // there and goes on at the top of the next ones (CSS Fragmentation 3,
        // 4.4).
        let sliceable = break_height.is_some()
            && continuation.is_none()
            && planned.is_none()
            && paragraph_balance.is_none()
            && beside_floats.is_none()
            && beside.is_none()
            && column_float.is_none()
            && slices_at_column_end(tree, child, child_output.size.height, spanned);
        // The last column there is, which holds what is left of a box in
        // columns that cannot overflow.
        let last_column = fragment_height
            .is_none()
            .then(|| context.column_count.saturating_sub(1));
        // A column end in the starting edges of the box is a break before
        // it, which moves it to the next column instead.
        let edges = if sliceable && !avoid_column_break && split_lines_at.is_none() {
            lineless::starting_edges(tree, child, context.column_width)
        } else {
            Vec::new()
        };
        // What overflows the box goes on in the columns after it, so its
        // pieces reach that far.
        let reach = if sliceable {
            needed.max(margin_top + lineless::sliced_reach(tree, child, child_output.size.height))
        } else {
            needed
        };
        let slice_from = |column: usize, from: f32| {
            let height = break_height?;
            (sliceable
                && last_column.is_none_or(|last| column < last)
                && !(from > LINE_EPSILON
                    && lineless::cuts_starting_edge(&edges, height - from - margin_top)))
            .then(|| {
                // Overflow that would need more pieces than a box may have
                // is cut off at the end of the last one it may have.
                let reach = reach.min(
                    needed
                        .max(height * paragraph_group::MAX_SLICED_PIECES.saturating_sub(2) as f32),
                );
                sliced_leaf_placement(context, column, from, reach, height, last_column)
            })
            .flatten()
            .map(|placement| (placement, height))
        };
        if let Some(height) = break_height
            && continuation.is_none()
            && group_balance.is_none()
            && slice_from(column, from).is_none()
            && (column + 1 < context.column_count || fragment_height.is_some())
            && from > 0.0
            && (avoided_start
                || from + needed > height && !avoid_column_break && split_lines_at.is_none())
        {
            maximum = maximum.max(cursor - trailing);
            tree.fragment_tree
                .record_break(crate::fragment::BreakToken {
                    node_id: index,
                    child_index: order,
                    line_index: 0,
                });
            column += 1;
            cursor = 0.0;
            trailing = 0.0;
            beside = None;
        }
        let top = beside_floats.unwrap_or_else(|| beside.map_or(cursor, |spot| spot.top));
        // A box with no lines that reaches past the end of its column, where
        // it starts or where it moved to, is cut there and goes on at the
        // top of the next ones (CSS Fragmentation 3, 4.4).
        let sliced_leaf = slice_from(column, top);

        let column_context = context.in_column(
            column,
            context.origin_x + context.column_offset_x(column),
            context.origin_y + top,
        );
        // The room the floats before the child leave it, which is all of the
        // column when it goes beside none.
        let spot = beside.unwrap_or(FloatSpot {
            top,
            left: 0.0,
            right: 0.0,
        });
        // Block flow resolved the margins against the whole container; they
        // resolve against the column the child ends up in.
        let (margin_left, margin_right, x) = {
            let style = style_of(tree, child);
            let float = style.float();
            let (margin_left, margin_right) =
                column_horizontal_margins(&style, context.column_width, child_output.size.width);
            // A right-to-left container aligns its blocks to the right edge
            // of the column, leaving the room a narrower block does not use
            // to its left. A float sits at the edge of its own side in either
            // direction.
            let flush_right = match float {
                Float::Left => false,
                Float::Right => true,
                Float::None => context.rtl,
            };
            // `justify-self` places a block in the room of the column the
            // floats leave it.
            let justified = (!float.is_floated() && slot_x.is_none())
                .then(|| {
                    let free = context.column_width
                        - spot.left
                        - spot.right
                        - margin_left
                        - margin_right
                        - child_output.size.width;
                    crate::layout::dispatch::block_flow::justified_offset(
                        tree,
                        child,
                        context.rtl,
                        free,
                    )
                })
                .flatten();
            let x = if let Some(slot_x) = slot_x {
                content_origin.x + context.column_offset_x(column) + slot_x
            } else if let Some(offset) = justified {
                content_origin.x
                    + context.column_offset_x(column)
                    + spot.left
                    + margin_left
                    + offset
            } else if flush_right {
                content_origin.x + context.right_flush_offset_x(column, child_output.size.width)
                    - margin_right
                    - spot.right
            } else if float.is_floated() && float_line.is_some() {
                // Block flow placed a float after another against the floats
                // it saw at the width of the whole container, so it is placed
                // from the edge of the column here.
                content_origin.x + context.column_offset_x(column) + spot.left + margin_left
            } else {
                // Block flow placed the child with its `position: relative`
                // inset. The painter adds that inset to a box placed in a
                // column and to everything inside it, so it is taken out of
                // the location here. A float is placed without the inset, so
                // its location has none to take out.
                let inset = if float.is_floated() {
                    0.0
                } else {
                    relative_inline_offset(&style, context.available_width)
                };
                child_layout.location.x - inset
                    + (margin_left - child_layout.margin.left)
                    + context.column_offset_x(column)
            };
            (margin_left, margin_right, x)
        };
        let y = content_origin.y + top + margin_top;
        // An empty block does not end the line, but a float with no height
        // still holds the top of the floats after it (CSS 2, 9.5.1 rule 5).
        if column_float.is_some() || !keeps_float_line(tree, child, skipped + needed) {
            float_line = column_float.map(|float| {
                let mut line = match (beside, float_line.take()) {
                    (Some(_), Some(line)) => line,
                    _ => FloatLine::at(column, top),
                };
                line.push(float, needed, spot, context.column_width);
                line
            });
        }
        child_layout.order = order as u32;
        child_layout.margin.left = margin_left;
        child_layout.margin.right = margin_right;
        child_layout.size = child_output.size;
        child_layout.location = Point { x, y };
        tree.set_unrounded_layout(NodeId::from(child), &child_layout);
        leave_block_offset_to_painter(tree, child);
        if let Some(placement) = planned {
            if let Some(root) = tree.nodes[child].ifc.as_mut() {
                // A sliced box holds its lines in its first piece, unless a
                // column end breaks between them; the pieces that hold none are
                // recorded as the pieces of a box with no lines (see
                // `push_sliced_box_pieces`).
                root.multicol_fragments = Some(
                    placement
                        .fragments
                        .iter()
                        .filter(|range| !placement.sliced || range.line_start < range.line_end)
                        .copied()
                        .collect(),
                );
                root.multicol_fragment_origins_recorded = true;
            }
            refresh_paragraph_boxes(
                tree,
                child,
                column_context,
                FlexFloatChain::of_ancestors(tree, child),
            );
            if let Some(group) = &group_balance {
                occupied.extend(place_wrapped_boxes(tree, group, local_order, context));
            }
        } else {
            // A block measured as one item of the balance stays whole in its
            // column, so no line of it may go to a later column.
            let whole_in_column = fragment_height.is_none() && measured.is_some();
            // A paragraph that starts down its column beside floats goes
            // on in the next columns from where its lines end in this one.
            let split = split_lines_at.zip(break_height);
            refresh_nested_text_fragments(
                tree,
                child,
                if let Some((_, height)) = split {
                    FragmentationContext {
                        available_height: Some(height),
                        ..column_context
                    }
                } else if whole_in_column {
                    FragmentationContext {
                        column_count: column_context.column_index + 1,
                        ..column_context
                    }
                } else {
                    column_context
                },
            );
            if let Some((content_top, height)) = split
                && let Some(root) = tree.nodes[child].ifc.as_mut()
                && let Some(fragments) = lines_below_column_top(
                    root,
                    content_top,
                    height,
                    column_context,
                    fragment_height.is_none(),
                )
            {
                root.multicol_fragments = Some(fragments);
                refresh_paragraph_boxes(
                    tree,
                    child,
                    column_context,
                    FlexFloatChain::of_ancestors(tree, child),
                );
            }
        }
        if let Some(balance) = &paragraph_balance
            && balance.child == child
            && let Some(root) = tree.nodes[balance.leaf].ifc.as_mut()
        {
            root.multicol_fragments = Some(balance.fragments.clone());
            refresh_paragraph_boxes(
                tree,
                balance.leaf,
                column_context,
                FlexFloatChain::of_ancestors(tree, balance.leaf),
            );
        }
        let Some(child_fragment) = tree
            .fragment_tree
            .try_push(crate::fragment::LayoutFragment {
                node_id: child,
                parent: Some(container_fragment),
                fragmentainer: column_context.column_index,
                rect: crate::fragment::FragmentRect {
                    x: child_layout.location.x,
                    y,
                    width: child_output.size.width,
                    height: child_output.size.height,
                },
                fragmentainer_clip: None,
                fragment_index: 0,
                fragment_count: 1,
                line_start: None,
                line_end: None,
            })
        else {
            return fallback_height;
        };
        tree.fragment_tree.reparent_roots(child, child_fragment);
        // A box with no lines that the columns sliced has a piece in each
        // column it reaches after the first.
        if let (Some(placement), Some((_, output, ..)), Some(group)) =
            (planned, measured, group_balance.as_ref())
            && placement.sliced
            && placement.fragments.len() > 1
            && push_sliced_box_pieces(
                tree,
                child,
                child_fragment,
                placement,
                output.size.height,
                group.height,
                false,
            )
            .is_none()
        {
            return fallback_height;
        }
        if let Some((placement, height)) = &sliced_leaf
            && push_sliced_box_pieces(
                tree,
                child,
                child_fragment,
                placement,
                child_output.size.height,
                *height,
                true,
            )
            .is_none()
        {
            return fallback_height;
        }
        // The boxes inside a wrapper whose boxes joined the flow have their
        // pieces in the columns the flow gave them.
        let wrapped = match group_balance.as_ref() {
            Some(group) if planned.is_some() && group.wraps(local_order) => {
                // The pieces come first, so that the boxes in each column
                // sit in the piece there.
                let pieces = group
                    .placement_of(local_order)
                    .zip(group.wrapper_end(local_order))
                    .map_or(
                        Some(WrapperPieces::single(child_fragment)),
                        |(placement, end)| {
                            push_wrapper_pieces(
                                tree,
                                child,
                                child_fragment,
                                &placement,
                                end,
                                group.height,
                                context,
                                None,
                            )
                        },
                    );
                if pieces
                    .and_then(|pieces| {
                        record_wrapped_fragments(
                            tree,
                            group,
                            local_order,
                            child_fragment,
                            pieces,
                            context,
                        )
                    })
                    .is_none()
                {
                    return fallback_height;
                }
                true
            }
            _ => false,
        };
        if let Some(plan) = &continuation {
            if apply_nested_continuation(tree, plan).is_none() {
                return fallback_height;
            }
            occupied.extend(column..=column + plan.columns);
            column += plan.columns;
            cursor = plan.end + margin_bottom;
            trailing = margin_bottom;
            maximum = maximum.max(fragment_height.unwrap_or(0.0));
            if tree.nodes[child].kind() == NodeKind::Element {
                avoid_column_break_after_previous =
                    paragraph_group::avoids(tree.nodes[child].break_after);
            }
            continue;
        }
        let record_context = group_balance.as_ref().map_or_else(
            || {
                paragraph_balance
                    .as_ref()
                    .filter(|balance| balance.child == child)
                    .map(|balance| balance.height)
                    .or(split_lines_at.and(break_height))
                    .map_or(context, |height| FragmentationContext {
                        available_height: Some(height),
                        ..context
                    })
            },
            |group| FragmentationContext {
                available_height: Some(group.height),
                column_index: column,
                ..context
            },
        );
        let record_context = FragmentationContext {
            origin_y: content_origin.y,
            ..record_context
        };
        // The pieces of a sliced box whose lines a column end broke between
        // name the lines they hold.
        if !wrapped
            && !planned.is_some_and(splits_lines)
            && record_nested_ifc_box_fragments(
                tree,
                child,
                child_fragment,
                record_context,
                planned.is_some(),
            )
            .is_none()
        {
            return fallback_height;
        }
        // The lines of a balanced paragraph below wrappers occupy the
        // columns of the wrappers.
        let paragraph = paragraph_balance
            .as_ref()
            .filter(|balance| balance.child == child)
            .map_or(child, |balance| balance.leaf);
        if let Some(root) = tree.nodes[paragraph].ifc.as_ref()
            && let Some(ranges) = &root.multicol_fragments
        {
            occupied.extend(
                ranges
                    .iter()
                    .filter(|range| range.line_start < range.line_end)
                    .map(|range| range.fragmentainer),
            );
        } else if child_output.size.width > 0.0 && child_output.size.height > 0.0 {
            occupied.insert(column);
        }
        if let Some((placement, height)) = &sliced_leaf {
            occupied.extend(placement.first_column..=placement.last_column);
            maximum = maximum.max(*height);
            // The boxes after it follow its end, not what overflows it.
            (column, cursor) = if reach > needed + LINE_EPSILON {
                sliced_end(placement, needed, *height)
            } else {
                (placement.last_column, placement.last_y)
            };
            cursor += margin_bottom;
            trailing = margin_bottom;
        } else if let Some(placement) = planned {
            // A sliced box occupies every column a piece of it reaches.
            if placement.sliced {
                occupied.extend(placement.first_column..=placement.last_column);
            }
            column = placement.last_column;
            cursor = placement.last_y;
            trailing = 0.0;
            let group_height = group_balance.as_ref().map_or(0.0, |group| group.height);
            maximum = maximum.max(group_height);
            // The margin below the last box of balanced columns stays inside
            // them: it counted in the height divided among the columns, and
            // does not add to it.
            if fragment_height.is_none() {
                cursor = cursor.min(group_height);
            }
        } else if let Some((last_column, end)) = (definite_paragraphs || split_lines_at.is_some())
            .then(|| paragraph_end_in_later_column(tree, child, column))
            .flatten()
        {
            // A paragraph broken between definite-height columns hands the
            // end of its last piece to the next box.
            maximum = maximum.max(fragment_height.or(break_height).unwrap_or(0.0));
            column = last_column;
            cursor = end + margin_bottom;
            trailing = margin_bottom;
        } else {
            let bottom = y - content_origin.y + child_output.size.height + margin_bottom;
            // The floats of a line end where the lowest of them does.
            // A column end truncates the margin below the box, but not
            // the one below a monolithic float, whose margin box is whole.
            let truncated = if is_monolithic_float(tree, child) {
                0.0
            } else {
                margin_bottom
            };
            let end = bottom - truncated;
            let end = if beside.is_some() {
                (cursor - trailing).max(end)
            } else {
                end
            };
            cursor = if beside.is_some() {
                cursor.max(bottom)
            } else {
                bottom
            };
            trailing = cursor - end;
            if let Some(balance) = &paragraph_balance
                && balance.child == child
            {
                // The columns are as tall as the paragraph and its margins in
                // one column divided among them, or as the tallest piece when
                // that is more; the margin below the paragraph does not add to
                // them.
                let columns = context.column_count.saturating_sub(context.column_index);
                let divided = (margin_top + balance.stacked + margin_bottom) / columns as f32;
                cursor = (cursor - margin_bottom).max(divided);
                trailing = 0.0;
                // Lines past the last column of a container with a definite
                // height go on in overflow columns beside it, not below it.
                cursor = fragment_height.map_or(cursor, |height| cursor.min(height));
            }
        }
        if tree.nodes[child].kind() == NodeKind::Element {
            avoid_column_break_after_previous =
                paragraph_group::avoids(tree.nodes[child].break_after);
        }
    }
    // The floats the last blocks flowed beside reach below them.
    if let Some(run) = float_run
        && run.column == column
    {
        let end = (cursor - trailing).max(run.end);
        cursor = cursor.max(run.bottom);
        trailing = cursor - end;
    }
    // The columns are as tall as the positioned boxes in them need, even
    // where the content in flow ends higher.
    if let Some(height) = out_of_flow_height {
        maximum = maximum.max(height);
        let end = (cursor - trailing).min(height);
        cursor = cursor.min(height);
        trailing = cursor - end;
    }
    // Columns that fill in turn with no height to fill are one column that
    // nothing ends, which holds the positioned boxes whole.
    if retain_group
        && context.column_fill == ColumnFillValue::Auto
        && fragment_height.is_none()
        && !spanned
    {
        let tops: Vec<Option<f32>> = children
            .iter()
            .map(|&child| Some(tree.nodes[child].layout.location.y - content_origin.y))
            .collect();
        let boxes = out_of_flow_boxes(tree, index, children, &tops);
        let floor = out_of_flow_floor(tree, &boxes, maximum.max(cursor), 1);
        let end = (cursor - trailing).max(floor);
        cursor = cursor.max(floor);
        trailing = cursor - end;
    }
    maximum = maximum.max(divided_stream);
    // Columns filled in turn with no height to fill, as after the last
    // spanner of a container with `column-fill: auto`, are one column that
    // nothing ends, so the margin below its last box stays.
    if context.column_fill == ColumnFillValue::Auto && fragment_height.is_none() {
        trailing = 0.0;
    }
    // Balanced columns of a container with a definite height are as tall as
    // their content, which the rules between them follow. Pages that cut
    // the paragraphs of such a container fill its columns again.
    if retain_group
        || (definite_balance.is_some() && fragment_height.is_none()
            || definite_paragraphs
                && context.column_fill == ColumnFillValue::Balance
                && fragment_height.is_some()
                && tree.context.fragmentation_stack.len() <= 1)
            && !tree.context.unpaged_plain_columns
    {
        tree.nodes
            .column_results_mut(index)
            .multicol_groups
            .push(crate::fragment::MulticolGroup {
                context: FragmentationContext {
                    origin_x: content_origin.x,
                    origin_y: content_origin.y,
                    ..context
                },
                height: maximum.max(cursor - trailing),
                occupied,
                slice: None,
                run_start: children.first().copied(),
                min_height: 0.0,
            });
    }
    let minimum_height = if auto_measurements.is_some()
        && fragment_height.is_none()
        && (definite_balance.is_none() || bounded_by_maximum)
        && !multicol_has_nested_descendant(tree, index)
    {
        0.0
    } else {
        fragment_height
            .map(|height| fallback_height.min(height))
            .unwrap_or(fallback_height)
    };
    (maximum.max(cursor - trailing) + content_origin.y + block_end_inset).max(minimum_height)
}

/// Whether `child` is a float that a column end never breaks: its margin
/// box stays whole, the margin below it included.
fn is_monolithic_float(tree: &LayoutSession<'_>, child: usize) -> bool {
    is_floated(tree, child)
        && column_line_boxes::is_monolithic(tree, tree.style_views.cascade(), child)
}

/// The block size of the measured children of a column container in one
/// unbroken column, their adjoining margins collapsed (CSS 2, 8.3.1): the
/// margins between siblings, and the two of a box with no block size. With a
/// float among them, the stacked size `total` is taken as it is.
fn collapsed_stream(
    tree: &LayoutSession<'_>,
    measurements: &[(usize, LayoutOutput, BoxLayout, f32, f32, f32)],
    total: f32,
) -> f32 {
    if measurements
        .iter()
        .any(|&(child, ..)| is_floated(tree, child))
    {
        return total;
    }
    let mut stream = 0.0f32;
    let mut pending = CollapsibleMarginSet::ZERO;
    let in_flow = measurements
        .iter()
        .filter(|entry| tree.nodes[entry.0].layout_position() != Position::Absolute);
    for &(_, _, _, margin_top, margin_bottom, needed) in in_flow {
        pending = pending.collapse_with_margin(margin_top);
        let content = needed - margin_top - margin_bottom;
        if content > 0.0 {
            stream += pending.resolve() + content;
            pending = CollapsibleMarginSet::from_margin(margin_bottom);
        } else {
            pending = pending.collapse_with_margin(margin_bottom);
        }
    }
    stream + pending.resolve()
}

/// The last column of `child`'s line pieces and the block end of the piece
/// there, from the column's top, when they reach past `column`.
fn paragraph_end_in_later_column(
    tree: &Document,
    child: usize,
    column: usize,
) -> Option<(usize, f32)> {
    let root = tree.nodes[child].ifc.as_ref()?;
    let last = root
        .multicol_fragments
        .as_ref()?
        .iter()
        .rfind(|range| range.line_start < range.line_end)?;
    if last.fragmentainer <= column {
        return None;
    }
    let lines = &root.lines.as_ref()?.lines;
    let first = lines.get(last.line_start)?;
    let end = lines.get(last.line_end - 1)?;
    Some((
        last.fragmentainer,
        end.block_offset() + end.block_size() - first.block_offset(),
    ))
}

/// A nested column container that continues from one column of its outer
/// container into the following ones: its paragraphs fill a row of its own
/// columns in each outer column it reaches. A fragmentation context nested in
/// another is fragmented by the outer one too (CSS Fragmentation 3, 2).
struct NestedContinuation {
    /// The nested container's retained root record.
    root: usize,
    /// The nested container's children, by entry.
    children: Vec<usize>,
    rows: paragraph_group::Rows,
    /// The pieces of children that hold no lines, in place of the paragraph
    /// fragments of `rows`, whose heights they share.
    lineless: Vec<lineless::RowPiece>,
    /// The nested container's own columns.
    context: FragmentationContext,
    /// Its content-box origin in its border box.
    content_origin: Point<f32>,
    /// Whether `box-decoration-break: clone` gives every row's box its own
    /// padding and border (CSS Fragmentation 3, 5.4).
    cloned: bool,
    /// Block size of its block-end padding and border.
    block_end_inset: f32,
    /// Block offset of the outer column's top from the nested border box.
    row_top: f32,
    /// Inline distance between two outer columns.
    row_step: f32,
    /// Border-box block size of its first fragment, which reaches the end of
    /// the outer column.
    first_height: f32,
    /// Outer columns it reaches after the first.
    columns: usize,
    /// Its border-box block end in the last outer column it reaches, from
    /// that column's top.
    end: f32,
    /// The rows of columns of a container with a column height that wraps,
    /// which take the place of the rows above.
    column_rows: Option<rows::NestedRows>,
}

impl NestedContinuation {
    /// Block offset of the content box in the box of a row after the first:
    /// the block-start padding and border of a box that clones them, else
    /// zero because a continued box that slices has none.
    fn continued_origin_y(&self) -> f32 {
        if self.cloned {
            self.content_origin.y
        } else {
            0.0
        }
    }

    /// Block size of the block-end padding and border that a box that clones
    /// them keeps below the content of every row but the last, else zero.
    fn cloned_end_inset(&self) -> f32 {
        if self.cloned {
            self.block_end_inset
        } else {
            0.0
        }
    }

    /// Border-box block size of the box of a row after the first and before
    /// the last, whose columns are `content` high.
    fn row_box_height(&self, content: f32) -> f32 {
        self.continued_origin_y() + content + self.cloned_end_inset()
    }
}

/// Plan how the nested column container `child`, laid out at `cursor` in a
/// column of `outer`, continues in the following outer columns.
/// Rows continue in outer overflow columns past the last one, as the outer
/// container has a definite height (CSS Multi-column 1, 8.2). `break_before`
/// says a break before the container is allowed, which is preferred to
/// cutting a child that holds no lines at the end of this column. `None`
/// when it fits in the rest of the column, or when its content is neither
/// plain paragraphs nor children without lines, or when the fragment budget
/// cannot hold the rows, which also sets `limit_exceeded` for the caller to
/// weigh against another placement.
#[allow(clippy::too_many_arguments)]
fn plan_nested_continuation(
    tree: &mut LayoutSession<'_>,
    child: usize,
    outer: FragmentationContext,
    cursor: f32,
    fragmentainer_height: f32,
    margin_top: f32,
    border_box_size: Size<f32>,
    break_before: bool,
) -> Option<NestedContinuation> {
    let style = tree.nodes.multicol_style(child)?;
    let row_step = outer.column_offset_x(1) - outer.column_offset_x(0);
    // Rows of columns of a height of their own go on in the outer columns
    // whole, or cut at their ends. A container whose rows fit, or that the
    // rows do not lay out, goes on as below.
    let offset = cursor + margin_top;
    if style.rows.is_active()
        && rows::supported(tree, child).is_some()
        && let Some(plan) = rows::plan_nested(
            tree,
            child,
            border_box_size,
            offset,
            fragmentainer_height,
            outer.column_width,
        )
    {
        return Some(NestedContinuation {
            root: latest_root(tree, child)?,
            children: Vec::new(),
            rows: paragraph_group::Rows {
                fragments: Vec::new(),
                heights: Vec::new(),
            },
            lineless: Vec::new(),
            context: outer,
            content_origin: Point::ZERO,
            cloned: false,
            block_end_inset: 0.0,
            row_top: -offset,
            row_step,
            first_height: plan.first_height,
            columns: plan.columns,
            end: plan.end,
            column_rows: Some(plan),
        });
    }
    let node = layout_node(tree, child);
    let css = style_of(tree, child);
    // Children that hold no lines are cut at any block offset, so their
    // container may also have a definite height and continue in overflow
    // columns of the outer container (CSS Multi-column 1, 8.2).
    let lineless_children = style
        .horizontal
        .then(|| lineless::supported(tree, child, false))
        .flatten();
    // A box that avoids breaks inside, has a minimum height or generated
    // content keeps its previous layout: the rows below hold its paragraph
    // lines only.
    if (lineless_children.is_none() && (style.height_definite || !css.size().height.is_auto()))
        || !style.horizontal
        || !css.min_size().height.is_auto()
        || !css.max_size().height.is_auto()
        || node.has_logical_min_block_size
        || node.has_before_or_after_content
        || node.break_inside != raikiri_style::property::BreakInside::Auto
    {
        return None;
    }
    let (padding, border) = (css.padding(), css.border());
    let basis = outer.column_width;
    let inset = |value| multicol_resolve_inset(tree, value, basis);
    let content_origin = Point {
        x: inset(padding.left) + inset(border.left),
        y: inset(padding.top) + inset(border.top),
    };
    let block_end_inset = inset(padding.bottom) + inset(border.bottom);
    let content_width =
        border_box_size.width - content_origin.x - inset(padding.right) - inset(border.right);
    // A box that clones its decorations has the block-end padding and border
    // in every fragment, and the block-start ones in every fragment but the
    // first (CSS Fragmentation 3, 5.4). A continued box that slices has
    // neither, so its rows hold content up to the end of the outer column.
    // Padding and border that leave a row no room for content keep the box
    // from continuing in rows.
    let cloned = node.clones_box_decorations;
    let (continued_origin_y, cloned_end_inset) = if cloned {
        (content_origin.y, block_end_inset)
    } else {
        (0.0, 0.0)
    };
    let first = fragmentainer_height - cursor - margin_top - content_origin.y - cloned_end_inset;
    let later = fragmentainer_height - continued_origin_y - cloned_end_inset;
    let first_height = content_origin.y + first + cloned_end_inset;
    let content_height = border_box_size.height - content_origin.y - block_end_inset;
    if content_height <= first + 0.001 {
        return None;
    }
    let context = FragmentationContext::resolve(content_width, None, style)?;
    let row_top = -(cursor + margin_top);
    let max_pieces = tree
        .fragment_tree
        .limit
        .saturating_sub(tree.fragment_tree.fragments.len());
    if let Some(children) = lineless_children {
        let rows = lineless::fill_rows(
            tree,
            &children,
            context.column_count,
            context.column_fill,
            style.height_definite.then_some(content_height),
            first,
            later,
            max_pieces,
        )?;
        // Cutting a box at the end of the outer column is a last resort
        // when content before the container offers a break between boxes
        // (CSS Fragmentation 3, 4.4): the container then starts in the next
        // outer column instead.
        if break_before && cursor > 0.0 && cuts_a_box_at_the_first_row_end(&rows.pieces) {
            return None;
        }
        let root = latest_root(tree, child)?;
        let columns = rows.heights.len() - 1;
        let end = continued_origin_y + rows.heights[columns] + block_end_inset;
        if end > fragmentainer_height + 0.001 {
            return None;
        }
        return Some(NestedContinuation {
            root,
            children,
            rows: paragraph_group::Rows {
                fragments: Vec::new(),
                heights: rows.heights,
            },
            lineless: rows.pieces,
            context,
            content_origin,
            cloned,
            block_end_inset,
            row_top,
            row_step,
            first_height,
            columns,
            end,
            column_rows: None,
        });
    }
    let root = latest_root(tree, child)?;
    let children: Vec<usize> = flow_children(tree, child)
        .into_iter()
        .filter(|&id| tree.nodes[id].is_in_document() && !tree.nodes[id].is_display_none())
        .collect();
    if children.iter().any(|&id| spanning::is_spanner(tree, id)) {
        return None;
    }
    let entries: Vec<_> = children
        .iter()
        .map(|&id| {
            let layout = tree.nodes[id].layout;
            (
                id,
                LayoutOutput::from_outer_size(layout.size),
                layout,
                layout.margin.top,
                layout.margin.bottom,
                layout.margin.top + layout.size.height + layout.margin.bottom,
            )
        })
        .collect();
    // The outer container has a definite height here, so the rows may also
    // fill overflow columns past its last one. Rows whose records outgrow the
    // fragment budget stop the planning, which reports the exhaustion. The
    // container's own record in the outer column comes before the rows'.
    let rows = match paragraph_group::fill_rows(
        tree,
        &entries,
        context,
        first,
        later,
        max_pieces.saturating_sub(1),
    ) {
        Ok(rows) => rows,
        Err(paragraph_group::RowsStop::Unsupported) => return None,
        Err(paragraph_group::RowsStop::Exhausted) => {
            tree.fragment_tree.limit_exceeded = true;
            return None;
        }
    };
    let columns = rows.heights.len().checked_sub(1).filter(|&n| n > 0)?;
    // The block-end padding and border must fit in the last outer column too.
    let end = continued_origin_y + rows.heights[columns] + block_end_inset;
    if end > fragmentainer_height + 0.001 {
        return None;
    }
    Some(NestedContinuation {
        root,
        children,
        rows,
        lineless: Vec::new(),
        context,
        content_origin,
        cloned,
        block_end_inset,
        row_top,
        row_step,
        first_height,
        columns,
        end,
        column_rows: None,
    })
}

/// Whether a box with a piece in the first row continues in a later one.
fn cuts_a_box_at_the_first_row_end(pieces: &[lineless::RowPiece]) -> bool {
    let first_row: std::collections::HashSet<usize> = pieces
        .iter()
        .filter(|piece| piece.row == 0)
        .map(|piece| piece.entry)
        .collect();
    pieces
        .iter()
        .any(|piece| piece.row > 0 && first_row.contains(&piece.entry))
}

/// The live root record of `node` laid out last.
fn latest_root(tree: &Document, node: usize) -> Option<usize> {
    (0..tree.fragment_tree.fragments.len())
        .rev()
        .find(|&index| {
            let fragment = &tree.fragment_tree.fragments[index];
            fragment.node_id == node
                && fragment.parent.is_none()
                && !tree.fragment_tree.is_retired(index)
        })
}

/// Record the planned rows of a nested column container, in place of the
/// records of its own balanced layout. The container's root is its box in the
/// first row; each later row gets a box of its own in its outer column, so
/// its background, border and overflow clip follow the row. Fragmentainers
/// number the nested columns row by row.
fn apply_nested_continuation(
    tree: &mut LayoutSession<'_>,
    plan: &NestedContinuation,
) -> Option<()> {
    if let Some(column_rows) = &plan.column_rows {
        return rows::apply_nested(tree, plan.root, column_rows, plan.row_top, plan.row_step);
    }
    let root = tree.fragment_tree.fragments[plan.root];
    tree.fragment_tree.fragments[plan.root].rect.height = plan.first_height;
    let replaced: std::collections::HashSet<usize> = plan.children.iter().copied().collect();
    let stale: Vec<usize> = tree
        .fragment_tree
        .fragments
        .iter()
        .enumerate()
        .filter(|(_, fragment)| {
            fragment.parent == Some(plan.root) && replaced.contains(&fragment.node_id)
        })
        .map(|(index, _)| index)
        .collect();
    tree.fragment_tree.retire_subtrees(stale);
    // Each row's box record and its content-box origin within that box.
    let last = plan.rows.heights.len() - 1;
    let mut row_boxes = vec![(plan.root, plan.content_origin)];
    for (row, &height) in plan.rows.heights.iter().enumerate().skip(1) {
        let index = tree
            .fragment_tree
            .try_push(crate::fragment::LayoutFragment {
                node_id: root.node_id,
                parent: root.parent,
                fragmentainer: root.fragmentainer + row,
                rect: crate::fragment::FragmentRect {
                    x: root.rect.x + row as f32 * plan.row_step,
                    y: root.rect.y + plan.row_top,
                    width: root.rect.width,
                    height: if row == last {
                        plan.end
                    } else {
                        plan.row_box_height(height)
                    },
                },
                fragmentainer_clip: None,
                fragment_index: 0,
                fragment_count: 1,
                line_start: None,
                line_end: None,
            })?;
        // A continued box has no block-start padding or border unless it
        // clones them.
        row_boxes.push((
            index,
            Point {
                x: plan.content_origin.x,
                y: plan.continued_origin_y(),
            },
        ));
    }
    // The origin of each row's box in the first box's coordinates.
    let row_origin = |row: usize| {
        if row == 0 {
            Point::ZERO
        } else {
            Point {
                x: row as f32 * plan.row_step,
                y: plan.row_top,
            }
        }
    };
    let mut first_rects = std::collections::HashMap::<usize, crate::fragment::FragmentRect>::new();
    let mut text = std::collections::HashMap::<usize, Vec<MulticolTextFragment>>::new();
    for fragment in &plan.rows.fragments {
        let child = plan.children[fragment.entry];
        let layout = tree.nodes[child].layout;
        let (row_box, content) = row_boxes[fragment.row];
        let column_x = content.x + plan.context.column_offset_x(fragment.column);
        let rect = crate::fragment::FragmentRect {
            x: column_x + layout.margin.left,
            y: content.y + fragment.y,
            width: layout.size.width,
            height: fragment.height,
        };
        let fragmentainer = fragment.row * plan.context.column_count + fragment.column;
        tree.fragment_tree
            .try_push(crate::fragment::LayoutFragment {
                node_id: child,
                parent: Some(row_box),
                fragmentainer,
                rect,
                fragmentainer_clip: Some(
                    crate::fragment::FragmentRect {
                        x: column_x,
                        y: content.y,
                        width: plan.context.column_width,
                        height: plan.rows.heights[fragment.row],
                    }
                    .into(),
                ),
                fragment_index: 0,
                fragment_count: 1,
                line_start: Some(fragment.line_start),
                line_end: Some(fragment.line_end),
            })?;
        let origin = row_origin(fragment.row);
        let rect = crate::fragment::FragmentRect {
            x: origin.x + rect.x,
            y: origin.y + rect.y,
            ..rect
        };
        let first = *first_rects.entry(child).or_insert(rect);
        text.entry(child).or_default().push(MulticolTextFragment {
            line_start: fragment.line_start,
            line_end: fragment.line_end,
            fragmentainer,
            x: rect.x - first.x,
            y: rect.y - first.y,
        });
    }
    for piece in &plan.lineless {
        let child = plan.children[piece.entry];
        let layout = tree.nodes[child].layout;
        let (row_box, content) = row_boxes[piece.row];
        let column_x = content.x + plan.context.column_offset_x(piece.column);
        let rect = crate::fragment::FragmentRect {
            x: column_x,
            y: content.y + piece.y,
            width: layout.size.width,
            height: piece.height,
        };
        tree.fragment_tree
            .try_push(crate::fragment::LayoutFragment {
                node_id: child,
                parent: Some(row_box),
                fragmentainer: piece.row * plan.context.column_count + piece.column,
                rect,
                // A box that stays in one column is not cut.
                fragmentainer_clip: (piece.count > 1).then_some(
                    crate::fragment::FragmentRect {
                        x: column_x,
                        y: content.y,
                        width: layout.size.width.max(plan.context.column_width),
                        height: plan.rows.heights[piece.row],
                    }
                    .into(),
                ),
                fragment_index: piece.index,
                fragment_count: piece.count,
                line_start: None,
                line_end: None,
            })?;
        if piece.index == 0 {
            let origin = row_origin(piece.row);
            tree.nodes[child].layout.location = Point {
                x: origin.x + rect.x,
                y: origin.y + rect.y,
            };
            leave_block_offset_to_painter(tree, child);
        }
    }
    // Column rules are drawn in each row's box, which the row's group names
    // by its fragmentainer. The row's box shows the part of the whole box
    // that its block range covers, unless the box clones its decorations and
    // so is no slice of a whole box.
    let mut box_start = 0.0;
    let mut rows: Vec<crate::fragment::MulticolGroup> = plan
        .rows
        .heights
        .iter()
        .enumerate()
        .map(|(row, &height)| {
            let box_height = match row {
                0 => plan.first_height,
                row if row == last => plan.end,
                _ => plan.row_box_height(height),
            };
            let slice = (box_start, box_start + box_height);
            box_start = slice.1;
            crate::fragment::MulticolGroup {
                context: FragmentationContext {
                    origin_x: row_boxes[row].1.x,
                    origin_y: row_boxes[row].1.y,
                    available_height: Some(height),
                    column_index: root.fragmentainer + row,
                    ..plan.context
                },
                height,
                occupied: std::collections::BTreeSet::new(),
                slice: (!plan.cloned).then_some(slice),
                run_start: None,
                min_height: 0.0,
            }
        })
        .collect();
    for fragment in &plan.rows.fragments {
        if fragment.line_start < fragment.line_end {
            rows[fragment.row].occupied.insert(fragment.column);
        }
    }
    for piece in &plan.lineless {
        if piece.height > 0.0 {
            rows[piece.row].occupied.insert(piece.column);
        }
    }
    tree.nodes.column_results_mut(root.node_id).multicol_rows = rows;
    for (child, fragments) in text {
        let first = first_rects[&child];
        let node = &mut tree.nodes[child];
        node.layout.location = Point {
            x: first.x,
            y: first.y,
        };
        node.layout.size.height = first.height;
        if let Some(root) = node.ifc.as_mut() {
            root.multicol_fragments = Some(fragments);
            root.multicol_fragment_origins_recorded = true;
        }
        leave_block_offset_to_painter(tree, child);
    }
    Some(())
}

/// Whether `id` is a column container that puts the lines inside it in its
/// own columns. A paragraph with floats is not split in its own columns: it
/// is laid out in one column as wide as the container, or, below a row flex
/// container, its lines are split in the columns of the container around it,
/// which place them. The column properties do not apply to an inline box
/// (CSS Multi-column 1, 2).
fn keeps_lines_in_own_columns(tree: &LayoutSession<'_>, id: usize) -> bool {
    use crate::layout::ifc::boxes::IfcBoxKind;
    let node = &tree.nodes[id];
    node.is_multicol_container()
        && node.display() != DisplayValue::Inline
        && !node
            .ifc
            .as_ref()
            .is_some_and(|root| root.boxes.iter().any(|box_| box_.kind == IfcBoxKind::Float))
}

// cov:ignore: nested box and float fragment records are exercised by the ignored flex-float WPT.
fn record_nested_ifc_box_fragments(
    tree: &mut LayoutSession<'_>,
    subtree_root: usize,
    parent_fragment: usize,
    context: FragmentationContext,
    edges_sliced: bool,
) -> Option<()> {
    let Some(height) = context.available_height.filter(|height| *height > 0.0) else {
        return Some(());
    };
    // A wrapper that fills its box with a color and holds a plain paragraph
    // has a box of its own in each column the paragraph reaches.
    let wrapper_fragments = tree.nodes[subtree_root].ifc.is_none()
        && tree.nodes[subtree_root].paints_background_color
        && painted_wrapper_leaf(tree, subtree_root).is_some();
    // Floats that ride the lines of a subtree root that the paragraph planner
    // placed go with those lines, as its atomic inlines do.
    let line_floats_of_root = edges_sliced
        .then(|| line_floats(tree, subtree_root))
        .flatten()
        .filter(|floats| !floats.is_empty());
    let subtree_has_float =
        line_floats_of_root.is_none() && multicol_subtree_has_float(tree, subtree_root);
    // The column the subtree root was placed in by its multicol container.
    let root_column = tree.fragment_tree.fragments[parent_fragment].fragmentainer;
    let mut existing_fragments = std::collections::HashMap::<(usize, usize), usize>::new();
    // Both scopes are properties of a node's ancestor chain. Carry them down
    // the traversal instead of walking to the root again for every node.
    let mut pending = vec![(
        subtree_root,
        FlexFloatChain::of_ancestors(tree, subtree_root),
        tree.nodes[subtree_root].has_logical_min_block_size,
    )];
    while let Some((node_id, flex_float_chain, nested_logical_minimum_scope)) = pending.pop() {
        // A column container below the subtree root assigns the lines inside
        // it to its own columns, not to these: the outer columns only move it
        // as a whole, with the box that holds it.
        if node_id != subtree_root && keeps_lines_in_own_columns(tree, node_id) {
            continue;
        }
        let nested_row_flex_scope = flex_float_chain.is_scope();
        let lines = tree.nodes[node_id]
            .ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .cloned();
        let mut placements = lines
            .as_ref()
            .map(|lines| lines.fragment_box_placements.clone())
            .unwrap_or_default();
        // Non-float nested text needs explicit ranges only when lines cross
        // columns. Break-avoided logical minimum children keep block placement.
        let line_ranges = (nested_row_flex_scope
            || (!subtree_has_float && !nested_logical_minimum_scope))
            .then(|| {
                lines
                    .as_ref()
                    .and_then(|lines| lines.fragmentainer_line_ranges.clone())
                    .or_else(|| {
                        tree.nodes[node_id]
                            .ifc
                            .as_ref()
                            .and_then(|root| root.multicol_fragments.clone())
                    })
            })
            .flatten()
            .filter(|ranges| nested_row_flex_scope || ranges.len() > 1);
        // A subpixel column height can make one tall float span millions of
        // fragmentainers. Cap expanded placements before building paint paths.
        const MAX_NESTED_FLOAT_FRAGMENTS: usize = 1_024;
        let mut placement_keys = placements
            .iter()
            .map(|placement| (placement.node_id, placement.fragmentainer))
            .collect::<std::collections::HashSet<_>>();
        let mut last_placement_columns = std::collections::HashMap::<usize, usize>::new();
        for placement in &placements {
            last_placement_columns
                .entry(placement.node_id)
                .and_modify(|last| *last = (*last).max(placement.fragmentainer))
                .or_insert(placement.fragmentainer);
        }
        let mut overflow_clip_heights = std::collections::HashMap::<usize, f32>::new();
        for source in placements.clone() {
            if !is_floated(tree, source.node_id) {
                continue;
            }
            let logical_top =
                source.fragmentainer.saturating_sub(root_column) as f32 * height + source.rect.y;
            let last_column = root_column.saturating_add(
                (((logical_top + source.rect.height).max(0.0) / height).ceil() as usize)
                    .saturating_sub(1),
            );
            for column in source.fragmentainer.saturating_add(1)..=last_column {
                if placements.len() >= MAX_NESTED_FLOAT_FRAGMENTS {
                    break;
                }
                if !placement_keys.insert((source.node_id, column)) {
                    continue;
                }
                placements.push(crate::layout::ifc::root::IfcBoxFragment {
                    node_id: source.node_id,
                    fragmentainer: column,
                    rect: crate::fragment::FragmentRect {
                        y: source.rect.y - (column - source.fragmentainer) as f32 * height,
                        ..source.rect
                    },
                });
                last_placement_columns
                    .entry(source.node_id)
                    .and_modify(|last| *last = (*last).max(column))
                    .or_insert(column);
            }
            let last_emitted = last_placement_columns[&source.node_id];
            if last_emitted < last_column {
                // Keep the unexpanded tail visible in the final emitted
                // column when the defensive fragment budget is exhausted.
                let remaining_bottom = source.rect.y + source.rect.height
                    - last_emitted.saturating_sub(source.fragmentainer) as f32 * height;
                overflow_clip_heights
                    .entry(last_emitted)
                    .and_modify(|clip| *clip = clip.max(remaining_bottom))
                    .or_insert(remaining_bottom);
            }
        }
        if !placements.is_empty() || line_ranges.is_some() {
            // Index ranges and placements by column once; scanning every
            // range and placement again for each column is quadratic in the
            // column count. A column takes its first range, as in source
            // order, together with that range's ordinal.
            let mut columns = std::collections::BTreeMap::<usize, ColumnEntries>::new();
            for (index, placement) in placements.iter().enumerate() {
                columns
                    .entry(placement.fragmentainer)
                    .or_default()
                    .placements
                    .push(index);
            }
            if let Some(ranges) = &line_ranges {
                for (index, range) in ranges.iter().enumerate() {
                    columns
                        .entry(range.fragmentainer)
                        .or_default()
                        .range
                        .get_or_insert((index, *range));
                }
            }

            // A paragraph that is the subtree root owns its fragments: the
            // one it was placed with, and one at the top of each later
            // column it continues in. A column container that holds its own
            // paragraph is no such root: its ranges name its own columns, and
            // the container stays one box in the column it was placed in.
            let root_owns_fragments = node_id == subtree_root
                && !tree.nodes[node_id].is_multicol_container()
                && tree.fragment_tree.fragments[parent_fragment].node_id == node_id;
            // Its ranges give each line its block offset in the paragraph,
            // so lines in a later column would be drawn that far below the
            // column top. Draw each range from its own fragment instead.
            // That leaves the first column as it was only when its range
            // starts at the paragraph's top.
            if root_owns_fragments
                && let (Some(ranges), Some(lines)) = (&line_ranges, &lines)
                && ranges
                    .iter()
                    .any(|range| range.fragmentainer != root_column)
                && ranges.iter().all(|range| {
                    lines.lines.get(range.line_start).is_some_and(|first| {
                        range.y == first.block_offset()
                            && (range.fragmentainer != root_column || first.block_offset() == 0.0)
                    })
                })
                && let Some(root) = tree.nodes[node_id].ifc.as_mut()
            {
                root.multicol_fragment_origins_recorded = true;
            }

            let mut path = Vec::new();
            let mut current = node_id;
            while current != subtree_root {
                path.push(current);
                current = tree.parent_of(current).unwrap_or(subtree_root);
            }
            path.reverse();
            let plain_block_path = !subtree_has_float
                && !nested_logical_minimum_scope
                && tree.nodes[subtree_root].layout_display() == Display::Block
                && tree.nodes[node_id].ifc_writing_mode()
                    == Some(shodo::geometry::WritingMode::HorizontalTb)
                && path
                    .iter()
                    .all(|&ancestor| tree.nodes[ancestor].layout_display() == Display::Block);
            let node_offset_y = path
                .iter()
                .map(|&ancestor| tree.nodes[ancestor].layout.location.y)
                .sum::<f32>();
            // Block flow placed the boxes of the path with the block offsets
            // of their `position: relative` insets. A relative offset moves a
            // box after the columns break it (CSS Position 3, 3.4), so a slice
            // in a later column keeps those offsets below the column top.
            let relative_offset_y = path
                .iter()
                .map(|&ancestor| {
                    crate::layout::block_flow_relative_offset_y(
                        tree.document,
                        tree.style_views.cascade(),
                        ancestor,
                    )
                })
                .sum::<f32>();

            // An atomic inline sits on a line, so it belongs to the column of
            // that line: it gets a fragment in the paragraph's fragment of
            // that column, as the paragraph's fragments would each paint it
            // otherwise.
            if (root_owns_fragments || plain_block_path)
                && !nested_row_flex_scope
                && !tree.nodes[node_id].is_multicol_container()
                && let (Some(ranges), Some(lines)) = (&line_ranges, &lines)
            {
                let (recorded, mut atomics) =
                    tree.nodes[node_id]
                        .ifc
                        .as_ref()
                        .map_or((false, Vec::new()), |root| {
                            (
                                root.multicol_fragment_origins_recorded,
                                crate::layout::ifc::boxes::atomic_fragments(
                                    &root.boxes,
                                    &lines.lines,
                                    ranges,
                                ),
                            )
                        });
                // A float of the lines goes to the column of the line it
                // starts on.
                let root_floats = line_floats_of_root
                    .iter()
                    .flatten()
                    .filter(|_| node_id == subtree_root);
                atomics.extend(root_floats.filter_map(|float| {
                    let range = ranges
                        .iter()
                        .find(|range| (range.line_start..range.line_end).contains(&float.line));
                    range.map(|range| (float.node, *range))
                }));
                for (atomic, range) in atomics {
                    let layout = tree.nodes[atomic].layout;
                    // The first line of a range is drawn at the top of its
                    // fragment, or at the range's own offset.
                    let range_top = if recorded { 0.0 } else { range.y };
                    let first_line = lines.lines[range.line_start].block_offset();
                    columns
                        .entry(range.fragmentainer)
                        .or_default()
                        .placements
                        .push(placements.len());
                    placements.push(crate::layout::ifc::root::IfcBoxFragment {
                        node_id: atomic,
                        fragmentainer: range.fragmentainer,
                        rect: crate::fragment::FragmentRect {
                            x: layout.location.x,
                            y: range_top + layout.location.y - first_line,
                            width: layout.size.width,
                            height: layout.size.height,
                        },
                    });
                }
            }

            for (column, entries) in columns {
                let column_x =
                    context.column_offset_x(column) - context.column_offset_x(root_column);
                let line_range = entries.range.map(|(_, range)| range);
                let line_bottom = line_range
                    .and_then(|range| {
                        lines
                            .as_ref()?
                            .lines
                            .get(range.line_end.checked_sub(1)?)
                            .map(|line| line.block_offset() + line.block_size())
                    })
                    .unwrap_or(0.0);
                // A slice of this paragraph in a later column than the
                // subtree root starts at the top of that column: move the
                // path up by the block offset of its first line below the
                // root's column-top position. Earlier content can leave the
                // previous column short of its end (widows and orphans), so
                // whole column heights would drift.
                let line_shift = line_range
                    .filter(|_| !nested_row_flex_scope && column != root_column)
                    .map(|range| {
                        tree.nodes[subtree_root].layout.location.y - context.origin_y
                            + node_offset_y
                            + range.y
                            - relative_offset_y
                    });
                let column_delta = match line_range {
                    Some(_) if !nested_row_flex_scope => line_shift.unwrap_or(0.0),
                    _ => column.saturating_sub(root_column) as f32 * height,
                };
                // The bottom of the last line is measured from the column
                // top where this slice is painted, so a shifted slice drops
                // the offset of its first line.
                let tail_shift = line_range
                    .filter(|_| line_shift.is_some())
                    .map_or(0.0, |range| node_offset_y + range.y - relative_offset_y);
                let tail_line_bottom = lines
                    .as_ref()
                    .filter(|lines| lines.unfragmented_tail_column == Some(column))
                    .map(|_| node_offset_y + line_bottom)
                    .map_or(0.0, |bottom| bottom - tail_shift);
                let overflow_float_bottom = overflow_clip_heights
                    .get(&column)
                    .map(|bottom| node_offset_y + bottom)
                    .unwrap_or(0.0);
                let column_clip_height = height.max(tail_line_bottom).max(overflow_float_bottom);
                let mut parent = parent_fragment;
                let mut parent_offset = Point::ZERO;
                let fragment_index = entries.range.map_or(0, |(index, _)| index);
                let fragment_count = line_ranges.as_ref().map_or(1, Vec::len);
                // Height of the box fragment that draws `range`: its lines,
                // or, for a slice the paragraph goes on from, down to the
                // fragmentainer edge, including unused space left by
                // paragraph break minima.
                // A piece that the edge below the last line follows alone,
                // in a piece of its own, ends with that line (Chromium).
                let edge_follows = line_ranges.as_ref().is_some_and(|ranges| {
                    ranges
                        .get(fragment_index + 1)
                        .is_some_and(|next| next.line_start >= next.line_end)
                });
                let slice_height =
                    |range: MulticolTextFragment,
                     extend: bool,
                     base: crate::fragment::LayoutFragment| {
                        if range.line_start >= range.line_end {
                            // The piece of the edge alone holds no line.
                            return 0.0;
                        }
                        if extend && fragment_index + 1 < fragment_count && !edge_follows {
                            let top = if fragment_index == 0 {
                                base.rect.y - context.origin_y
                            } else {
                                0.0
                            };
                            return (height - top).max(0.0);
                        }
                        lines
                            .as_ref()
                            .and_then(|lines| {
                                let first = lines.lines.get(range.line_start)?;
                                let last = lines.lines.get(range.line_end.checked_sub(1)?)?;
                                Some(last.block_offset() + last.block_size() - first.block_offset())
                            })
                            .unwrap_or(base.rect.height)
                            .max(0.0)
                    };
                // The wrapper that is the subtree root has a box in each
                // column its paragraph reaches. The first column keeps the
                // fragment it was placed with; a later one is a sibling of it
                // at the column top, and the path continues from there.
                let mut wrapper_fragment = None;
                if wrapper_fragments
                    && plain_block_path
                    && !nested_row_flex_scope
                    && let Some(range) = line_range
                {
                    let base = tree.fragment_tree.fragments[parent_fragment];
                    let fragment_height = slice_height(range, true, base);
                    if base.fragmentainer == column {
                        let fragment = &mut tree.fragment_tree.fragments[parent_fragment];
                        fragment.rect.height = fragment_height;
                        fragment.fragment_index = fragment_index;
                        fragment.fragment_count = fragment_count;
                    } else {
                        let fragment_id =
                            tree.fragment_tree
                                .try_push(crate::fragment::LayoutFragment {
                                    node_id: subtree_root,
                                    parent: base.parent,
                                    fragmentainer: column,
                                    rect: crate::fragment::FragmentRect {
                                        x: base.rect.x + context.column_offset_x(column)
                                            - context.column_offset_x(base.fragmentainer),
                                        y: context.origin_y,
                                        width: base.rect.width,
                                        height: fragment_height,
                                    },
                                    fragmentainer_clip: None,
                                    fragment_index,
                                    fragment_count,
                                    line_start: None,
                                    line_end: None,
                                })?;
                        parent = fragment_id;
                        wrapper_fragment =
                            Some((fragment_id, node_offset_y + range.y - relative_offset_y));
                    }
                }
                // `edges_sliced` tells that the planner placed the lines of the
                // paragraph with the padding and border above its first line
                // and below its last, which its pieces slice: each piece is
                // the whole box, clipped to its column, with its lines drawn
                // from the content box. A piece after the first begins at the
                // column top with the lines, so its box begins above the
                // column by the edge above the first line, and a piece that
                // goes on ends below the column by the edge below the last
                // line, so neither edge shows where the paragraph breaks.
                let origins_recorded = tree.nodes[node_id]
                    .ifc
                    .as_ref()
                    .is_some_and(|root| root.multicol_fragment_origins_recorded);
                // The planner placed the lines of the paragraph with the
                // edges of its box, which each piece carries.
                let planned = edges_sliced
                    && origins_recorded
                    && root_owns_fragments
                    && fragment_count > 1
                    && cuts_block_edges(layout_node(tree, node_id));
                let (edge_start, edge_end) = if planned {
                    block_edges(&tree.nodes[node_id].layout)
                } else {
                    (0.0, 0.0)
                };
                let edged = edge_start > 0.0 || edge_end > 0.0;
                // With `box-decoration-break: clone` each piece is a box of
                // its own, which holds both edges around its lines, so none
                // is cut; a piece that the paragraph goes on from runs to the
                // end of its column (CSS Fragmentation 3, 5.4).
                let cloned = edged && layout_node(tree, node_id).clones_box_decorations;
                let sliced = edged && !cloned;
                let last = fragment_index + 1 == fragment_count;
                // A box with effects sized from the whole box, such as a
                // shadow, shows them beyond its true start and end, which
                // only the breaks cut.
                let open_window = if layout_node(tree, node_id).paints_whole_box_effects {
                    (fragment_index == 0, last)
                } else {
                    (false, false)
                };
                // How far the box of the piece begins above its first line.
                let piece_lead = if fragment_index > 0 && sliced {
                    edge_start
                } else {
                    0.0
                };
                if root_owns_fragments && let Some(range) = line_range {
                    let base = tree.fragment_tree.fragments[parent_fragment];
                    // The first piece that ends with its lines holds the
                    // edge above them too.
                    let extent = slice_height(range, origins_recorded, base)
                        + if edge_follows && fragment_index == 0 {
                            edge_start
                        } else {
                            0.0
                        };
                    let fragment_height = extent
                        + if sliced {
                            piece_lead + edge_end
                        } else if cloned && last {
                            edge_start + edge_end
                        } else {
                            0.0
                        };
                    // How far each piece runs down its column, which the
                    // pieces of a sliced box, stitched together, paint the
                    // whole box from; the last holds the edge below the box.
                    if let Some(root) = tree.nodes[node_id].ifc.as_mut() {
                        let pieces = &mut root.multicol_piece_extents;
                        if fragment_index == 0 || !planned {
                            pieces.clear();
                        }
                        if planned {
                            pieces.resize(fragment_count, None);
                            let end = if last { edge_end } else { 0.0 };
                            pieces[fragment_index] = Some((extent + end, piece_lead));
                        }
                    }
                    // The column clips the box of a piece of a sliced box,
                    // unless the piece ends above the column's end, before
                    // the edge that goes on alone, or is that edge, which
                    // overflows the column when it is taller. The ink of its
                    // lines shows past the clip, as in Chromium.
                    let piece_bottom = piece_lead + extent + if last { edge_end } else { 0.0 };
                    let window = |rect: crate::fragment::FragmentRect| {
                        let mut clip =
                            paragraph_group::column_window(rect, context, height, open_window);
                        let bottom = rect.y + piece_bottom;
                        if edge_follows || range.line_start >= range.line_end {
                            let top = clip.rect.y;
                            clip.rect.height = if edge_follows {
                                bottom - top
                            } else {
                                clip.rect.height.max(bottom - top)
                            };
                        }
                        clip.clips_content = false;
                        clip
                    };
                    let fragment_id = if base.fragmentainer == column {
                        let fragment = &mut tree.fragment_tree.fragments[parent_fragment];
                        fragment.rect.height = fragment_height;
                        fragment.line_start = Some(range.line_start);
                        fragment.line_end = Some(range.line_end);
                        fragment.fragment_index = fragment_index;
                        fragment.fragment_count = fragment_count;
                        if sliced {
                            fragment.fragmentainer_clip = Some(window(fragment.rect));
                        }
                        parent_fragment
                    } else {
                        let rect = crate::fragment::FragmentRect {
                            x: base.rect.x + context.column_offset_x(column)
                                - context.column_offset_x(base.fragmentainer),
                            y: context.origin_y - piece_lead,
                            width: base.rect.width,
                            height: fragment_height,
                        };
                        tree.fragment_tree
                            .try_push(crate::fragment::LayoutFragment {
                                node_id,
                                parent: base.parent,
                                fragmentainer: column,
                                rect,
                                fragmentainer_clip: sliced.then(|| window(rect)),
                                fragment_index,
                                fragment_count,
                                line_start: Some(range.line_start),
                                line_end: Some(range.line_end),
                            })?
                    };
                    existing_fragments.insert((node_id, column), fragment_id);
                    parent = fragment_id;
                }
                for &ancestor in &path {
                    let layout = tree.nodes[ancestor].layout;
                    let is_flex_item = tree.parent_of(ancestor).is_some_and(|parent| {
                        tree.nodes[parent].formatting_context == FormattingContext::Flex
                    });
                    // Move a plain block path into its column once; descendants
                    // retain their local coordinates. The path below a wrapper
                    // fragment at the column top only drops the offset of its
                    // first line.
                    let y = if ancestor == subtree_root || is_flex_item {
                        layout.location.y
                    } else if let Some((_, top)) = wrapper_fragment.filter(|(id, _)| *id == parent)
                    {
                        layout.location.y - top
                    } else if plain_block_path && parent != parent_fragment {
                        layout.location.y
                    } else {
                        layout.location.y - column_delta
                    };
                    let fragment_id =
                        if let Some(&fragment_id) = existing_fragments.get(&(ancestor, column)) {
                            let fragment = &mut tree.fragment_tree.fragments[fragment_id];
                            extend_fragment_clip(fragment, column_clip_height);
                            if ancestor == node_id
                                && let Some(range) = line_range
                            {
                                fragment.line_start = Some(range.line_start);
                                fragment.line_end = Some(range.line_end);
                            }
                            fragment_id
                        } else {
                            let fragment_id =
                                tree.fragment_tree
                                    .try_push(crate::fragment::LayoutFragment {
                                        node_id: ancestor,
                                        parent: Some(parent),
                                        fragmentainer: column,
                                        rect: crate::fragment::FragmentRect {
                                            x: layout.location.x
                                                + if parent == parent_fragment {
                                                    column_x
                                                } else {
                                                    0.0
                                                },
                                            y,
                                            width: layout.size.width,
                                            height: layout.size.height,
                                        },
                                        // The column cuts the box of the
                                        // ancestor; the lines below it are
                                        // drawn by column, and their ink
                                        // shows past its end, as in
                                        // Chromium.
                                        fragmentainer_clip: Some({
                                            let mut clip: raikiri_traits::PaintClip =
                                                crate::fragment::FragmentRect {
                                                    x: if parent == parent_fragment {
                                                        column_x
                                                    } else {
                                                        -parent_offset.x
                                                    },
                                                    y: -parent_offset.y,
                                                    width: context.column_width,
                                                    height: column_clip_height,
                                                }
                                                .into();
                                            clip.clips_content = false;
                                            clip
                                        }),
                                        fragment_index: 0,
                                        fragment_count: 1,
                                        line_start: (ancestor == node_id)
                                            .then_some(line_range)
                                            .flatten()
                                            .map(|range| range.line_start),
                                        line_end: (ancestor == node_id)
                                            .then_some(line_range)
                                            .flatten()
                                            .map(|range| range.line_end),
                                    })?;
                            existing_fragments.insert((ancestor, column), fragment_id);
                            fragment_id
                        };
                    parent = fragment_id;
                    parent_offset.x += layout.location.x;
                    parent_offset.y += if plain_block_path {
                        tree.fragment_tree.fragments[fragment_id].rect.y
                    } else {
                        layout.location.y
                    };
                }

                for placement in entries.placements.iter().map(|&index| &placements[index]) {
                    let fragment_id =
                        tree.fragment_tree
                            .try_push(crate::fragment::LayoutFragment {
                                node_id: placement.node_id,
                                parent: Some(parent),
                                fragmentainer: column,
                                rect: placement.rect,
                                fragmentainer_clip: Some(
                                    crate::fragment::FragmentRect {
                                        x: if parent == parent_fragment {
                                            column_x
                                        } else {
                                            -parent_offset.x
                                        },
                                        // A box that begins above the column top
                                        // by `piece_lead` has its column below
                                        // that much of it.
                                        y: -parent_offset.y
                                            + if path.is_empty() && sliced {
                                                piece_lead
                                            } else {
                                                0.0
                                            },
                                        width: context.column_width,
                                        height: column_clip_height,
                                    }
                                    .into(),
                                ),
                                fragment_index: 0,
                                fragment_count: 1,
                                line_start: None,
                                line_end: None,
                            })?;
                    existing_fragments.insert((placement.node_id, column), fragment_id);
                }
            }
        }
        pending.extend(
            tree.nodes[node_id]
                .children
                .iter()
                .copied()
                .filter(|&child| {
                    tree.nodes[child].is_in_document() && !tree.nodes[child].is_display_none()
                })
                .map(|child| {
                    (
                        child,
                        flex_float_chain.below(tree, child),
                        nested_logical_minimum_scope
                            || tree.nodes[child].has_logical_min_block_size,
                    )
                }),
        );
    }
    Some(())
}

/// The ranges and placements of one nested node that land in one column.
#[derive(Default)]
struct ColumnEntries {
    /// The first line range in the column and its ordinal among all ranges.
    range: Option<(usize, MulticolTextFragment)>,
    /// Indices of the column's box placements, in source order.
    placements: Vec<usize>,
}

/// What a node's ancestor chain, the node included, contributes to the
/// row-flex float scope: walking up, the chain ends at the nearest vertical
/// writing mode (no scope) or multicol container. Floats count up to and
/// including that container; row flex boxes count only below it.
#[derive(Clone, Copy)]
enum FlexFloatChain {
    /// Neither a multicol container nor a vertical writing mode above.
    Open,
    /// A vertical writing mode comes before any multicol container.
    Vertical,
    Multicol {
        horizontal: bool,
        row_flex: bool,
        float: bool,
    },
}

impl FlexFloatChain {
    fn of_ancestors(tree: &LayoutSession<'_>, node_id: usize) -> Self {
        let chain: Vec<_> = tree.inclusive_ancestors(node_id).collect();
        chain
            .into_iter()
            .rev()
            .fold(Self::Open, |above, id| above.below(tree, id))
    }

    /// The chain of `node_id`, whose parent's chain is `self`.
    fn below(self, tree: &LayoutSession<'_>, node_id: usize) -> Self {
        let node = layout_node(tree, node_id);
        if node
            .authored_writing_mode
            .is_some_and(WritingMode::is_vertical)
        {
            return Self::Vertical;
        }
        // Whether the box is a float, or holds one on its lines.
        let float = || {
            is_floated(tree, node_id)
                || node
                    .ifc
                    .as_ref()
                    .and_then(|root| root.lines.as_ref())
                    .is_some_and(|lines| {
                        lines
                            .fragment_box_placements
                            .iter()
                            .any(|placement| is_floated(tree, placement.node_id))
                    })
        };
        if let Some(multicol) = tree.nodes.multicol_style(node_id) {
            return Self::Multicol {
                horizontal: multicol.horizontal,
                row_flex: false,
                float: float(),
            };
        }
        let Self::Multicol {
            horizontal,
            row_flex: above_row_flex,
            float: above_float,
        } = self
        else {
            return self;
        };
        let row_flex = node.formatting_context == FormattingContext::Flex
            && style_of(tree, node_id).flex_direction_is_row();
        Self::Multicol {
            horizontal,
            row_flex: above_row_flex || row_flex,
            float: above_float || float(),
        }
    }

    /// Whether a row flex box and a float share the nearest horizontal
    /// multicol container.
    fn is_scope(self) -> bool {
        matches!(
            self,
            Self::Multicol {
                horizontal: true,
                row_flex: true,
                float: true,
            }
        )
    }
}

fn extend_fragment_clip(fragment: &mut crate::fragment::LayoutFragment, height: f32) {
    if let Some(clip) = fragment.fragmentainer_clip.as_mut() {
        clip.rect.height = clip.rect.height.max(height);
    }
}

fn multicol_subtree_has_float(tree: &LayoutSession<'_>, subtree_root: usize) -> bool {
    let mut pending = vec![subtree_root];
    while let Some(node_id) = pending.pop() {
        let node = layout_node(tree, node_id);
        if !node.is_in_document() || node.is_display_none() {
            continue;
        }
        if is_floated(tree, node_id) {
            return true;
        }
        pending.extend(node.children.iter().copied());
    }
    false
}

/// Split lines, given by their block-start and block-end offsets, over the
/// columns of `context` from its current column on: by the column height
/// when it is definite, else balanced by count; then `widows` and `orphans`
/// move lines across each break. Returns `(first, end, column)` ranges.
fn line_ranges_in_columns(
    extents: &[(f32, f32)],
    context: FragmentationContext,
    preserve_block_offsets: bool,
) -> Vec<(usize, usize, usize)> {
    let line_count = extents.len();
    if line_count == 0 {
        return Vec::new();
    }
    let available_columns = context.column_count.saturating_sub(context.column_index);
    let mut ranges = Vec::with_capacity(available_columns.max(1).min(line_count));
    let mut start = 0usize;
    let definite_height = context.available_height.filter(|height| *height > 0.0);
    if let Some(height) = definite_height
        && !preserve_block_offsets
    {
        // Lines that do not fit in the columns of a definite-height container
        // continue in as many overflow columns as they need (CSS Multi-column
        // 1, 8.2).
        let mut column = context.column_index;
        while start < line_count {
            let end = column_end(extents, start, height);
            ranges.push((start, end, column));
            column += 1;
            start = end;
        }
    } else if preserve_block_offsets
        && let Some(height) = context.available_height.filter(|height| *height > 0.0)
    {
        while start < line_count {
            let column_offset = (extents[start].0.max(0.0) / height).floor() as usize;
            let column = context.column_index.saturating_add(column_offset);
            let mut end = start + 1;
            while end < line_count
                && (extents[end].0.max(0.0) / height).floor() as usize == column_offset
            {
                end += 1;
            }
            ranges.push((start, end, column));
            start = end;
        }
    } else {
        if available_columns == 0 {
            return Vec::new();
        }
        for column in 0..available_columns {
            if start >= line_count {
                break;
            }
            let origin = extents.get(start).map_or(0.0, |extent| extent.0);
            let mut end = start;
            while end < line_count {
                let fits = context
                    .available_height
                    .filter(|height| *height > 0.0)
                    .map(|height| {
                        extents
                            .get(end)
                            .is_some_and(|extent| extent.1 - origin <= height + f32::EPSILON)
                    })
                    .unwrap_or_else(|| {
                        let remaining = line_count - start;
                        let target = remaining.div_ceil(available_columns - column);
                        end - start < target
                    });
                if !fits && end > start {
                    break;
                }
                end += 1;
            }
            ranges.push((
                start,
                end.max(start + 1).min(line_count),
                context.column_index + column,
            ));
            start = end.max(start + 1).min(line_count);
        }
        if let Some(last) = ranges.last_mut()
            && last.1 < line_count
        {
            last.1 = line_count;
        }
    }

    respect_orphans_and_widows(&mut ranges, context);
    ranges
}

/// Move lines between the pieces `ranges` of a paragraph so that a piece
/// after a break holds the `widows` of `context` where the piece before it
/// keeps its `orphans`. Lines move one break at a time, from the first.
fn respect_orphans_and_widows(ranges: &mut [(usize, usize, usize)], context: FragmentationContext) {
    // CSS Fragmentation §3.3 constrains each line break. If the final
    // fragment would contain fewer than `widows` lines, move lines from the
    // preceding fragment while preserving its `orphans` minimum. This is the
    // smallest safe adjustment because the shaped layout and line metrics do
    // not change; only the fragment ranges move.
    let orphans = context.orphans.max(1);
    let widows = context.widows.max(1);
    for boundary in 0..ranges.len().saturating_sub(1) {
        let left_len = ranges[boundary].1 - ranges[boundary].0;
        let right_len = ranges[boundary + 1].1 - ranges[boundary + 1].0;
        if right_len < widows {
            let movable = left_len.saturating_sub(orphans);
            let moved = (widows - right_len).min(movable);
            ranges[boundary].1 -= moved;
            ranges[boundary + 1].0 -= moved;
        }
    }
}

/// Find the smallest column height that fits `extents` within the available
/// columns, with at least `orphans` lines in every column that a break
/// follows, and no shorter than the first `orphans` and the last `widows`
/// lines. The returned height is then used to fill each column in source
/// order, including a partially filled final column.
///
/// A definite `available_height` caps the columns: lines that do not fit
/// within it fill it and go on in overflow columns (CSS Multi-column 1, 8.2),
/// so there is nothing to balance and the answer is `None`.
fn balanced_column_height(extents: &[(f32, f32)], context: FragmentationContext) -> Option<f32> {
    let available_columns = context.column_count.saturating_sub(context.column_index);
    if extents.is_empty() || available_columns == 0 {
        return None;
    }
    let mut low = extents
        .iter()
        .map(|(top, bottom)| (bottom - top).max(0.0))
        .fold(0.0_f32, f32::max);
    let mut high = extents.last()?.1 - extents.first()?.0;
    if !low.is_finite() || !high.is_finite() || high < low {
        return None;
    }
    // The columns the lines take at `height`, when the column of the last one
    // exists and no column is taller than `height`.
    let columns_at = |height: f32| {
        let trial_context = FragmentationContext {
            available_height: Some(height),
            ..context
        };
        let ranges = line_ranges_in_columns(extents, trial_context, false);
        (ranges
            .last()
            .is_some_and(|&(_, _, column)| column < context.column_count)
            && ranges.iter().all(|&(start, end, _)| {
                extents[end - 1].1 - extents[start].0 <= height + f32::EPSILON
            }))
        .then_some(ranges)
    };
    if let Some(cap) = context.available_height.filter(|height| *height > 0.0)
        && cap < high
    {
        columns_at(cap)?;
        high = cap;
    }
    // A break leaves at least `orphans` lines before it and `widows` after
    // it, so the columns are first made tall enough for the first `orphans`
    // and the last `widows` lines, as in Chromium. The widows give way to
    // the orphans when the paragraph cannot hold both, and lines taller than
    // the cap of a definite height are dropped. A break in the middle may
    // still leave fewer than `widows` lines in a middle column (see
    // `respect_orphans_and_widows`).
    let count = extents.len();
    let orphans = context.orphans.max(1).min(count);
    let widows = context.widows.max(1).min(count - orphans).max(1);
    let first = extents[orphans - 1].1 - extents[0].0;
    let last = extents[count - 1].1 - extents[count - widows].0;
    low = [first, last]
        .into_iter()
        .filter(|&lines| lines <= high)
        .fold(low, f32::max);

    // The columns never need to be taller than `limit`: the cap of a definite
    // height, or all the lines in one column.
    let limit = high;
    for _ in 0..32 {
        if high - low <= 0.001 {
            break;
        }
        let height = (low + high) * 0.5;
        if columns_at(height).is_some() {
            high = height;
        } else {
            low = height;
        }
    }

    // A column that a break follows keeps at least `orphans` lines: a break
    // that leaves fewer lines before it is not an option, so the columns grow,
    // one step at a time to the next height at which a column takes another
    // line, until every such column does. `widows` is only checked through
    // the starting height: the columns after a break give up lines to it
    // when they can, and when they cannot, the last column keeps the lines
    // it has. When no height below `limit`
    // keeps the `orphans`, the answer is `limit`. After too many steps the
    // `orphans` are given up and the last height stands.
    let orphans = context.orphans.max(1);
    let keeps_orphans = |height: f32| {
        columns_at(height).is_some_and(|ranges| {
            ranges
                .iter()
                .rev()
                .skip(1)
                .all(|&(start, end, _)| end - start >= orphans)
        })
    };
    for _ in 0..MAX_ORPHAN_STEPS {
        if keeps_orphans(high) {
            return Some(high);
        }
        match next_taller_column(extents, high) {
            Some(next) if next < limit => high = next,
            _ => return Some(limit),
        }
    }
    Some(high)
}

/// The most steps `balanced_column_height` takes while it grows the columns to
/// keep the `orphans` of each, so that a huge `orphans` costs a bounded number
/// of passes over the lines.
const MAX_ORPHAN_STEPS: usize = 256;

/// Whether `child`, which goes `kind` of beside floats, is a paragraph whose
/// lines break between columns where they are: one that shares the floats'
/// context, with no block-edge padding or border, no authored height and
/// nothing that avoids a break inside it.
fn splits_beside_floats(
    tree: &LayoutSession<'_>,
    child: usize,
    kind: Option<BesideFloats>,
) -> bool {
    kind == Some(BesideFloats::Flows)
        && tree.nodes[child].ifc.is_some()
        && can_balance_paragraph_box(tree, child, BlockEdges::Refused)
}

/// Whether the paragraph `child`, whose content starts `content_top` below
/// the top of its column, ends `orphans` of its lines, or all of them when it
/// has fewer, within the column's `height`.
fn first_piece_fits(
    tree: &LayoutSession<'_>,
    child: usize,
    content_top: f32,
    height: f32,
    orphans: usize,
) -> bool {
    tree.nodes[child]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .and_then(|lines| {
            let lines = &lines.lines;
            lines.get(orphans.max(1).min(lines.len()).checked_sub(1)?)
        })
        .is_some_and(|line| {
            content_top + line.block_offset() + line.block_size() <= height + LINE_EPSILON
        })
}

/// The pieces of the paragraph `root` in columns `height` tall when its
/// content starts `content_top` below the top of the column of `context`:
/// the lines that end within that column stay in it, and each next column
/// starts with the first line that did not fit the one before. With
/// `balanced`, the last column of `context` takes all the lines left.
fn lines_below_column_top(
    root: &crate::layout::ifc::root::IfcRoot,
    content_top: f32,
    height: f32,
    context: FragmentationContext,
    balanced: bool,
) -> Option<Vec<MulticolTextFragment>> {
    let extents: Vec<(f32, f32)> = root
        .lines
        .as_ref()?
        .lines
        .iter()
        .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
        .collect();
    let last_column = balanced.then(|| context.column_count.saturating_sub(1));
    // The column of `context` holds the lines that end within the room below
    // `content_top`, and at least one.
    // A paragraph without lines has no pieces.
    extents.first()?;
    let mut start = extents
        .iter()
        .skip(1)
        .position(|extent| content_top + extent.1 > height + f32::EPSILON)
        .filter(|_| last_column.is_none_or(|last| context.column_index < last))
        .map_or(extents.len(), |fitting| fitting + 1);
    let mut ranges = vec![(0, start, context.column_index)];
    let mut column = context.column_index;
    while start < extents.len() {
        column += 1;
        let end = if last_column.is_some_and(|last| column >= last) {
            extents.len()
        } else {
            column_end(&extents, start, height)
        };
        ranges.push((start, end, column));
        start = end;
    }
    respect_orphans_and_widows(&mut ranges, context);
    Some(
        ranges
            .into_iter()
            .map(|(start, end, column)| MulticolTextFragment {
                line_start: start,
                line_end: end,
                fragmentainer: column,
                x: 0.0,
                y: extents[start].0,
            })
            .collect(),
    )
}

/// The end of the column that starts at the line `start` and takes lines for as
/// long as they fit in `height`, and at least one line.
fn column_end(extents: &[(f32, f32)], start: usize, height: f32) -> usize {
    let origin = extents[start].0;
    let mut end = start + 1;
    while end < extents.len() && extents[end].1 - origin <= height + f32::EPSILON {
        end += 1;
    }
    end
}

/// The least height above `height` at which the columns that take the lines
/// greedily at `height` would take one more line, if there is one.
fn next_taller_column(extents: &[(f32, f32)], height: f32) -> Option<f32> {
    let mut next: Option<f32> = None;
    let mut start = 0;
    while start < extents.len() {
        let end = column_end(extents, start, height);
        if let Some(line) = extents.get(end) {
            let taller = line.1 - extents[start].0;
            next = Some(next.map_or(taller, |least| least.min(taller)));
        }
        start = end;
    }
    next
}

/// The height of columns that balance in a container with the definite
/// `height`, given the `balanced` height their content needs: columns are as
/// tall as the content needs, up to that height (CSS Multi-column 1, 8.1).
/// `None` when the content needs all of `height` or more, and the columns
/// take it and go on in overflow columns.
fn balanced_below(balanced: f32, height: f32) -> Option<f32> {
    (balanced > 0.0 && balanced < height).then_some(balanced)
}

// cov:ignore: nested text fragment refresh is exercised by ignored multicol WPT reftests.
fn refresh_nested_text_fragments(
    tree: &mut LayoutSession<'_>,
    node_id: usize,
    context: FragmentationContext,
) {
    // Auto fill without a block constraint has no soft column breaks.
    let context =
        if context.available_height.is_none() && context.column_fill == ColumnFillValue::Auto {
            FragmentationContext {
                column_count: context.column_index.saturating_add(1),
                ..context
            }
        } else {
            context
        };
    let float_fragmentainer = tree.parent_of(node_id).and_then(|parent| {
        let parent_root = tree.nodes[parent].ifc.as_ref()?;
        parent_root
            .lines
            .as_ref()?
            .fragment_box_placements
            .iter()
            .find(|placement| placement.node_id == node_id)
            .map(|placement| placement.fragmentainer)
    });
    refresh_nested_text_fragments_in(
        tree,
        node_id,
        context,
        FlexFloatChain::of_ancestors(tree, node_id),
        float_fragmentainer,
    );
}

/// `chain` is the row-flex float chain of `node_id`, and
/// `float_fragmentainer` the column of its first placement in its parent's
/// paragraph. Both are carried down so that the subtree walk does not search
/// ancestors or sibling placements again for every node.
fn refresh_nested_text_fragments_in(
    tree: &mut LayoutSession<'_>,
    node_id: usize,
    context: FragmentationContext,
    chain: FlexFloatChain,
    float_fragmentainer: Option<usize>,
) {
    // A nested column container assigns the lines below it to its own
    // columns when it is laid out; the outer columns only move it as a whole.
    if tree.nodes[node_id].is_multicol_container() {
        return;
    }
    let nested_row_flex_scope = chain.is_scope();
    let floated = is_floated(tree, node_id);
    // A paragraph laid out by the inline engine keeps its lines on its root:
    // its fragments go there, and only its boxes hold text of their own.
    if let Some(root) = tree.nodes[node_id].ifc.as_mut() {
        root.multicol_fragment_origins_recorded = false;
        let committed_ranges = root
            .lines
            .as_ref()
            .and_then(|lines| lines.fragmentainer_line_ranges.clone());
        let extents: Vec<(f32, f32)> = root
            .lines
            .as_ref()
            .map(|lines| {
                lines
                    .lines
                    .iter()
                    .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
                    .collect()
            })
            .unwrap_or_default();
        let fragments = if nested_row_flex_scope {
            float_fragmentainer
                .filter(|_| floated)
                .map(|fragmentainer| {
                    (!extents.is_empty())
                        .then_some(vec![MulticolTextFragment {
                            line_start: 0,
                            line_end: extents.len(),
                            fragmentainer,
                            x: 0.0,
                            y: extents[0].0,
                        }])
                        .unwrap_or_default()
                })
                .or(committed_ranges)
                .or_else(|| {
                    (!extents.is_empty()).then(|| {
                        line_ranges_in_columns(&extents, context, true)
                            .into_iter()
                            .map(|(start, end, column)| MulticolTextFragment {
                                line_start: start,
                                line_end: end,
                                fragmentainer: column,
                                x: 0.0,
                                y: extents[start].0,
                            })
                            .collect()
                    })
                })
        } else {
            committed_ranges.or_else(|| {
                (!extents.is_empty()).then(|| {
                    line_ranges_in_columns(&extents, context, false)
                        .into_iter()
                        .map(|(start, end, column)| MulticolTextFragment {
                            line_start: start,
                            line_end: end,
                            fragmentainer: column,
                            x: context.column_offset_x(column)
                                - context.column_offset_x(context.column_index),
                            y: extents[start].0,
                        })
                        .collect()
                })
            })
        };
        root.set_column_placement(fragments, Vec::new());
        refresh_paragraph_boxes(tree, node_id, context, chain);
        return;
    }
    // This node has no paragraph, so no child has a placement in it.
    let children = tree.nodes[node_id].children.clone();
    for child in children {
        if tree.nodes[child].is_in_document() && !tree.nodes[child].is_display_none() {
            let child_chain = chain.below(tree, child);
            refresh_nested_text_fragments_in(tree, child, context, child_chain, None);
        }
    }
}

/// Refresh the text fragments of the boxes of the paragraph `node_id`, whose
/// own fragments are assigned. `chain` is the row-flex float chain of the
/// paragraph.
fn refresh_paragraph_boxes(
    tree: &mut LayoutSession<'_>,
    node_id: usize,
    context: FragmentationContext,
    chain: FlexFloatChain,
) {
    // The boxes positioned inside the inline elements of its lines go with
    // those lines to their columns.
    // The paragraph places those whose containing block it is itself (CSS 2,
    // 10.1), from the static positions the columns gave them.
    if holds_out_of_flow_lines(tree, node_id) {
        let size = tree.nodes[node_id].layout.size;
        let mut output = LayoutOutput::HIDDEN;
        crate::layout::ifc::boxes::place_out_of_flow(tree, node_id, size, &mut output);
        if let Some(area) = output.oof_positioning_area {
            crate::layout::dispatch::layout_container_candidates(
                tree,
                NodeId::from(node_id),
                &output.oof_candidates,
                area,
            );
        }
    }
    let mut first_columns = HashMap::<usize, usize>::new();
    if let Some(lines) = tree.nodes[node_id]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
    {
        for placement in &lines.fragment_box_placements {
            first_columns
                .entry(placement.node_id)
                .or_insert(placement.fragmentainer);
        }
    }
    // An atomic inline sits on a line, so its text lies in the column of that
    // line, in one piece.
    let atomic_columns: HashMap<usize, usize> = tree.nodes[node_id]
        .ifc
        .as_ref()
        .filter(|_| !chain.is_scope())
        .and_then(|root| {
            let fragments = root.multicol_fragments.as_ref()?;
            let lines = root.lines.as_ref()?;
            Some(
                crate::layout::ifc::boxes::atomic_fragments(&root.boxes, &lines.lines, fragments)
                    .into_iter()
                    .map(|(atomic, fragment)| (atomic, fragment.fragmentainer))
                    // A float of the lines lies whole in the column of the
                    // line it starts on.
                    .chain(
                        line_floats(tree, node_id)
                            .into_iter()
                            .flatten()
                            .filter_map(|float| {
                                fragments
                                    .iter()
                                    .find(|range| {
                                        (range.line_start..range.line_end).contains(&float.line)
                                    })
                                    .map(|range| (float.node, range.fragmentainer))
                            }),
                    )
                    .collect(),
            )
        })
        .unwrap_or_default();
    // An out-of-flow box is laid out on its own, against its containing
    // block, so the columns do not break its content.
    let boxes: Vec<usize> = tree.nodes[node_id]
        .ifc
        .as_ref()
        .map_or_else(Vec::new, |root| {
            root.boxes
                .iter()
                .filter(|box_| box_.kind != crate::layout::ifc::boxes::IfcBoxKind::OutOfFlow)
                .map(|box_| box_.node)
                .collect()
        });
    for child in boxes {
        // A box may sit inside inline elements of the paragraph; only
        // those elements lie between it and this root.
        let between: Vec<_> = tree
            .ancestors(child)
            .take_while(|&id| id != node_id)
            .collect();
        let inside_root = tree.parent_of(between.last().copied().unwrap_or(child)) == Some(node_id);
        let child_chain = if inside_root {
            between
                .into_iter()
                .rev()
                .fold(chain, |above, id| above.below(tree, id))
                .below(tree, child)
        } else {
            FlexFloatChain::of_ancestors(tree, child) // cov:ignore: paragraph boxes are descendants of their root.
        };
        let float_fragmentainer = (tree.parent_of(child) == Some(node_id))
            .then(|| first_columns.get(&child).copied())
            .flatten();
        let child_context = atomic_columns
            .get(&child)
            .map_or(context, |&column| context.confined_to(column));
        refresh_nested_text_fragments_in(
            tree,
            child,
            child_context,
            child_chain,
            float_fragmentainer,
        );
    }
}

/// Visit every node of the arena once, each parent before its children.
pub(in crate::layout) fn visit_top_down(
    doc: &Document,
    mut visit: impl FnMut(Option<usize>, usize),
) {
    let mut resolved = vec![false; doc.nodes.len()];
    let mut chain = Vec::new();
    for start in 0..doc.nodes.len() {
        // Collect the unresolved part of this node's chain, then resolve it
        // from the top down.
        let mut current = Some(start);
        while let Some(id) = current.filter(|&id| !resolved[id]) {
            resolved[id] = true;
            chain.push(id);
            current = doc.parent_of(id);
        }
        while let Some(id) = chain.pop() {
            visit(doc.parent_of(id), id);
        }
    }
}

// cov:ignore: exercised by ignored WPT regression and multicol reftests; default coverage skips ignored reftests.
fn has_nonzero_horizontal_margin(cv: &ComputedValues) -> bool {
    let is_zero = |value: &ComputedLengthPercentageOrAuto| match value {
        ComputedLengthPercentageOrAuto::Px(px) | ComputedLengthPercentageOrAuto::Percent(px) => {
            px.abs() <= f32::EPSILON
        }
        _ => false,
    };
    !is_zero(&cv.margin.left) || !is_zero(&cv.margin.right)
}

/// Whether `id` has an `auto` width that follows from its height through a
/// preferred aspect ratio, so the box does not stretch to its container: from
/// a definite height, or from a `min-height` or `max-height` that the ratio
/// carries across to the width.
fn width_follows_height(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    let cv = &cascade.computed[id];
    matches!(cv.width, ComputedLengthPercentageOrAuto::Auto)
        && [&cv.height, &cv.min_height, &cv.max_height]
            .iter()
            .any(|size| !matches!(size, ComputedLengthPercentageOrAuto::Auto))
        && AuthoredBox::new(doc, cascade, id).has_preferred_aspect_ratio()
}

/// Ancestor-chain facts for every node of the arena, derived once with each
/// parent resolved before its children. The multicol preparation pass asks
/// these questions of every element; walking to the root for each one would
/// cost the node count times the tree depth. Rebreaking uses the same table
/// with fresh page-width and measured-font inputs.
pub(crate) struct AncestorFacts {
    /// A strict ancestor is a multicol container.
    multicol_ancestor: Vec<bool>,
    /// The node or an ancestor has a vertical or sideways writing mode.
    vertical: Vec<bool>,
    /// A strict ancestor is absolutely or fixed positioned.
    out_of_flow_ancestor: Vec<bool>,
    /// A strict ancestor establishes a flex, grid, or table formatting context,
    /// or takes its width from its height through an aspect ratio.
    non_block_flow_ancestor: Vec<bool>,
    /// The content width used to resolve descendants. Projected auto block
    /// widths replace their initial inherited value before descendants run.
    content_width: Vec<f32>,
    /// The nearest strict ancestor that supplies a containing content width.
    /// Auto and intrinsic widths are skipped unless this pass projects the auto width.
    containing_width_ancestor: Vec<Option<usize>>,
    /// An auto-width block this pass projects to contain descendants.
    projected_auto_width: Vec<bool>,
    /// A projected block that makes a block formatting context of its own. It
    /// keeps its border box clear of the floats beside it (CSS 2.1 section
    /// 9.5), so its `auto` width is the room they leave, which only layout
    /// knows. Its projected width still answers where a paragraph breaks
    /// again, but layout sizes it and the blocks inside it.
    context_root: Vec<bool>,
    /// The node, or an ancestor that sizes it, is a context root.
    in_context_root: Vec<bool>,
    /// Layout, not the authored widths, decides the width of the nearest
    /// strict ancestor with a box: it has an `auto` or keyword width, and this
    /// pass does not project it (it fits its content, or leaves room for its
    /// margins and the like) or sits in such a box itself. The width of the
    /// authored ancestor further up is not the width of the blocks inside.
    laid_out_container: Vec<bool>,
    /// The node or an ancestor has a `min-content`, `max-content` or
    /// `fit-content` width.
    intrinsic_width: Vec<bool>,
    /// The node is an inline box, whose `width` applies to neither it nor the
    /// blocks it holds.
    inline_box: Vec<bool>,
}

/// Whether the block `id` makes a block formatting context of its own: a
/// scroll container, a box with layout or paint containment or with
/// `align-content` other than `normal`, an HTML `button` (whose content button
/// layout centers as such an `align-content` does), or a multicol container. Overflow
/// propagated to the viewport is not the box's own.
/// Normal projection queries the source lazily; rebreaking supplies a value
/// cached before its additional walk.
fn roots_formatting_context(
    doc: &Document,
    cascade: &CascadeResult,
    id: usize,
    viewport_source: impl FnOnce() -> Option<usize>,
) -> bool {
    let cv = &cascade.computed[id];
    let scrolls = |overflow| !matches!(overflow, OverflowValue::Visible | OverflowValue::Clip);
    (scrolls(cv.overflow.x) || scrolls(cv.overflow.y)) && viewport_source() != Some(id)
        || cv
            .contain
            .contains(raikiri_style::property::Contain::LAYOUT)
        || cv.contain.contains(raikiri_style::property::Contain::PAINT)
        || cv.align_content != raikiri_style::property::ContentAlignmentValue::Normal
        || doc.nodes[id].is_html_button()
        || doc.nodes[id].is_multicol_container()
}

impl AncestorFacts {
    pub(crate) fn new(doc: &Document, cascade: &CascadeResult, fallback_width: f32) -> Self {
        let count = doc.nodes.len();
        let mut facts = Self {
            multicol_ancestor: vec![false; count],
            vertical: vec![false; count],
            out_of_flow_ancestor: vec![false; count],
            non_block_flow_ancestor: vec![false; count],
            content_width: vec![0.0; count],
            containing_width_ancestor: vec![None; count],
            projected_auto_width: vec![false; count],
            context_root: vec![false; count],
            in_context_root: vec![false; count],
            laid_out_container: vec![false; count],
            intrinsic_width: vec![false; count],
            inline_box: super::style_views::metadata::inline_boxes(doc, cascade),
        };
        visit_top_down(doc, |parent, id| {
            facts.resolve(doc, cascade, parent, id, fallback_width);
        });
        facts
    }

    /// Include layout-sized block contexts when breaking existing lines again.
    /// Projection keeps its narrower context-root classification; only this
    /// optional operation needs the contexts that projection cannot size.
    pub(crate) fn for_rebreak(
        doc: &Document,
        cascade: &CascadeResult,
        fallback_width: f32,
    ) -> Self {
        let mut facts = Self::new(doc, cascade, fallback_width);
        let viewport_source = super::body_overflow::viewport_overflow_source(doc, cascade);
        visit_top_down(doc, |parent, id| {
            let node = &doc.nodes[id];
            let has_box = node.kind() == NodeKind::Element
                && !facts.inline_box[id]
                && !matches!(node.display(), DisplayValue::None | DisplayValue::Contents);
            let context = has_box
                && (roots_formatting_context(doc, cascade, id, || viewport_source)
                    || matches!(
                        node.display(),
                        DisplayValue::FlowRoot
                            | DisplayValue::InlineBlock
                            | DisplayValue::TableCell
                            | DisplayValue::TableCaption
                    )
                    || node.roots_block_context()
                    || AuthoredBox::new(doc, cascade, id).is_floated()
                    || matches!(
                        node.position(),
                        PositionValue::Absolute | PositionValue::Fixed
                    ));
            facts.in_context_root[id] = context
                || parent.is_some_and(|parent| {
                    facts.in_context_root[parent]
                        && !facts.non_block_flow_ancestor[id]
                        && !facts.multicol_ancestor[id]
                });
        });
        facts
    }

    fn resolve(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        parent: Option<usize>,
        id: usize,
        fallback_width: f32,
    ) {
        let vertical_self = cascade
            .authored_writing_modes
            .get(id)
            .copied()
            .flatten()
            .is_some_and(WritingMode::is_vertical);
        let parent_width = parent.map_or(fallback_width, |parent| self.content_width[parent]);
        let cv = &cascade.computed[id];
        // The `width` of a non-atomic inline box does not apply to it, so it
        // supplies no width to the blocks it holds (CSS 2.1 section 10.3.1).
        let inline_box = self.inline_box[id];
        let authored_width = match cv.width {
            _ if inline_box => None,
            ComputedLengthPercentageOrAuto::Px(value) if value.is_finite() => Some(value),
            ComputedLengthPercentageOrAuto::Percent(value) if value.is_finite() => {
                Some(parent_width * value / 100.0)
            }
            ComputedLengthPercentageOrAuto::Calc(calc)
                if calc.px.is_finite() && calc.percent.is_finite() =>
            {
                Some(calc.px + parent_width * calc.percent / 100.0)
            }
            ComputedLengthPercentageOrAuto::Math(ref value) => {
                Some(raikiri_layout_style::AlignedCalc::resolve_math_expression(
                    value,
                    true,
                    parent_width,
                ))
            }
            _ => None,
        };
        self.content_width[id] = if doc.nodes[id].display() == DisplayValue::Contents {
            // Contents has no box; both preparation and rebreaking inherit its parent width.
            parent_width.max(0.0)
        } else if let Some(width) = authored_width {
            let width = width.max(0.0);
            let authored = AuthoredBox::new(doc, cascade, id);
            if authored.is_border_box() {
                (width - authored.horizontal_edges(parent_width.max(0.0))).max(0.0)
            } else {
                width
            }
        } else {
            parent_width.max(0.0)
        };
        // A vertical logical size can supply a keyword even if the physical
        // width is auto. Rebreaking needs this fact even without projection.
        self.intrinsic_width[id] = parent.is_some_and(|parent| self.intrinsic_width[parent])
            || ((cv.width.is_content_keyword() || cv.vertical_logical_size.is_some())
                && super::bridge::width_sized_by_keyword(doc, cascade, id));
        #[cfg(test)]
        assert!(
            self.intrinsic_width[id] || !super::bridge::width_sized_by_keyword(doc, cascade, id)
        );
        let Some(parent) = parent else {
            self.vertical[id] = vertical_self;
            return;
        };
        let values = &cascade.computed[parent];
        self.multicol_ancestor[id] =
            self.multicol_ancestor[parent] || doc.nodes[parent].is_multicol_container();
        self.vertical[id] = vertical_self || self.vertical[parent];
        self.out_of_flow_ancestor[id] = self.out_of_flow_ancestor[parent]
            || matches!(
                doc.nodes[parent].position(),
                PositionValue::Absolute | PositionValue::Fixed
            );
        self.non_block_flow_ancestor[id] = self.non_block_flow_ancestor[parent]
            || doc.nodes[parent].display().is_flex_or_grid_container()
            || super::dispatch::is_table_box(doc.nodes[parent].display())
            || width_follows_height(doc, cascade, parent);
        self.containing_width_ancestor[id] = if self.projected_auto_width[parent] {
            Some(parent)
        } else if doc.nodes[parent].display() == DisplayValue::Contents
            || values.width == ComputedLengthPercentageOrAuto::Auto
            || values.width.is_content_keyword()
            || self.inline_box[parent]
        {
            self.containing_width_ancestor[parent]
        } else {
            Some(parent)
        };
        self.laid_out_container[id] =
            if doc.nodes[parent].display() == DisplayValue::Contents || self.inline_box[parent] {
                // Neither has a box to size: the blocks inside belong to the
                // container around it.
                self.laid_out_container[parent]
            } else {
                match &values.width {
                    // A length is the width of the box wherever the box is.
                    ComputedLengthPercentageOrAuto::Px(_) => false,
                    // Layout decides an `auto` width, unless this pass
                    // projects it from a container whose width is known.
                    ComputedLengthPercentageOrAuto::Auto => {
                        !self.projected_auto_width[parent]
                            || self.context_root[parent]
                            || self.laid_out_container[parent]
                    }
                    width if width.is_content_keyword() => true,
                    // A percentage refers to the container, so it is as
                    // known as the container is.
                    _ => self.laid_out_container[parent],
                }
            };
        // Do not inspect sizing or alignment inside a formatting context
        // that resolves its own widths. The ancestor facts above still
        // apply to descendants and to the text rebreak pass.
        self.projected_auto_width[id] = !self.non_block_flow_ancestor[id]
            && !self.out_of_flow_ancestor[id]
            && self.can_project_auto_width(doc, cascade, id);
        // `laid_out_container` of the children reads `context_root[id]`, so it
        // is settled here, right after the projected test it depends on.
        self.context_root[id] = self.projected_auto_width[id]
            && roots_formatting_context(doc, cascade, id, || {
                super::body_overflow::viewport_overflow_source(doc, cascade)
            });
        // Only blocks in ordinary block flow below a root are sized by it.
        self.in_context_root[id] = self.context_root[id]
            || (self.in_context_root[parent]
                && !self.non_block_flow_ancestor[id]
                && !self.multicol_ancestor[id]);
        if self.projected_auto_width[id]
            && let Some(width) = self.authored_containing_width(id)
        {
            let authored = AuthoredBox::new(doc, cascade, id);
            let horizontal = authored.horizontal_edges(width);
            let content_constraint = |value: f32| {
                if authored.is_border_box() {
                    (value - horizontal).max(0.0)
                } else {
                    value
                }
            };
            let minimum = authored
                .min_width(width)
                .map(content_constraint)
                .unwrap_or(0.0);
            let maximum = authored.max_width(width).map(content_constraint);
            let content_width = ((width - horizontal).max(0.0)).max(minimum);
            self.content_width[id] = maximum
                .map(|maximum| content_width.min(maximum.max(minimum)))
                .unwrap_or(content_width);
        }
    }

    fn can_project_auto_width(&self, doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
        let node = &doc.nodes[id];
        if node.kind() != NodeKind::Element {
            return false;
        }
        let cv = &cascade.computed[id];
        if self.containing_width_ancestor[id].is_none()
            || self.multicol_ancestor[id]
            || self.vertical[id]
            || !matches!(
                node.display(),
                DisplayValue::Block | DisplayValue::InlineBlock
            )
            || cv.width != ComputedLengthPercentageOrAuto::Auto
            || !matches!(node.position(), PositionValue::Static)
            || has_nonzero_horizontal_margin(cv)
            // A float shrinks to fit, and so does a button, whose `auto` width
            // is the fit-content one; a box whose width follows its height
            // through the aspect ratio does not stretch.
            || node.fits_content_when_block_level()
            // A fieldset, a size query container or a box that spans the
            // columns roots its own formatting context, so its `auto` width
            // is the room the floats beside it leave.
            || node.roots_block_context()
            || AuthoredBox::new(doc, cascade, id).is_floated()
            || width_follows_height(doc, cascade, id)
            || AuthoredBox::new(doc, cascade, id).is_replaced()
            // A box that `justify-self` places at a position fits its content.
            || justify_self_positions(doc, cascade, id)
        {
            return false;
        }

        let scrolls = |overflow| !matches!(overflow, OverflowValue::Visible | OverflowValue::Clip);
        let engine_sized = node.display() == DisplayValue::InlineBlock
            || scrolls(cv.overflow.x)
            || scrolls(cv.overflow.y);
        // The inline engine sizes these boxes from the line width or float slot.
        let in_ifc_engine = engine_sized
            && !node.in_ifc_subtree()
            && doc.parent_of(id).is_some_and(|parent| {
                doc.nodes[parent].is_ifc_root() || doc.nodes[parent].in_ifc_subtree()
            });
        !in_ifc_engine
    }

    /// The content width supplied by the nearest authored or projected auto-width ancestor.
    pub(crate) fn authored_containing_width(&self, id: usize) -> Option<f32> {
        self.containing_width_ancestor
            .get(id)
            .copied()
            .flatten()
            .map(|ancestor| self.content_width[ancestor])
    }

    /// Layout, not the projected width, sized the horizontal box `id` or the
    /// box around it, because that box makes a formatting context of its own.
    pub(crate) fn sized_by_context_root(&self, id: usize) -> bool {
        self.in_context_root[id] && !self.vertical[id]
    }

    pub(crate) fn content_width(&self, id: usize) -> Option<f32> {
        self.content_width.get(id).copied()
    }

    /// `id` or one of its ancestors has a `min-content`, `max-content` or
    /// `fit-content` width.
    pub(crate) fn in_intrinsic_width(&self, id: usize) -> bool {
        self.intrinsic_width[id]
    }
}

// cov:ignore: exercised by the ignored foundation WPT run; default coverage skips ignored reftests.
pub(crate) fn line_height_px(cv: &ComputedValues) -> f32 {
    let font_size = cv.font_size.px().max(0.0);
    match cv.line_height {
        ComputedLineHeight::Length(value) => value.0.max(0.0),
        ComputedLineHeight::Number(value) => (font_size * value).max(0.0),
        ComputedLineHeight::Normal => (font_size * 1.2).max(0.0),
    }
}

/// The line ranges of a multicol container's own paragraph in its columns,
/// and the height the lines need: the tallest column. The lines fill the
/// columns of `context` by its column height when it is definite, else they
/// are balanced over them, with `widows` and `orphans` applied at each break
/// (CSS Multi-column 1, 7; CSS Fragmentation 3, 3.3). With `column-fill:auto`
/// and no definite height, soft breaks are disabled and all lines stay in the
/// current column.
pub(crate) fn root_column_fragments(
    lines: &crate::layout::ifc::root::IfcLines,
    context: FragmentationContext,
) -> (Vec<MulticolTextFragment>, f32) {
    group_column_fragments(lines, 0..lines.lines.len(), context, 0.0)
}

/// [`root_column_fragments`] for the lines `range` of the paragraph, which
/// stand with their first line at the block offset `y` of the root's content
/// box: a group of lines between two column spanners.
pub(crate) fn group_column_fragments(
    lines: &crate::layout::ifc::root::IfcLines,
    range: std::ops::Range<usize>,
    context: FragmentationContext,
    y: f32,
) -> (Vec<MulticolTextFragment>, f32) {
    let extents: Vec<(f32, f32)> = lines.lines[range.clone()]
        .iter()
        .map(|line| (line.block_offset(), line.block_offset() + line.block_size()))
        .collect();
    if extents.is_empty() {
        return (Vec::new(), 0.0);
    }
    // Columns that balance are as tall as the lines need, up to the definite
    // height of the container if it has one.
    let balanced_context = if context.column_fill != ColumnFillValue::Auto {
        balanced_column_height(&extents, context).map(|height| FragmentationContext {
            available_height: Some(height),
            ..context
        })
    } else {
        None
    };
    let layout_context = balanced_context.unwrap_or_else(|| {
        if context.available_height.is_none() && context.column_fill == ColumnFillValue::Auto {
            FragmentationContext {
                column_count: context.column_index.saturating_add(1),
                ..context
            }
        } else {
            context
        }
    });
    let ranges = line_ranges_in_columns(&extents, layout_context, false);
    let height = ranges
        .iter()
        .map(|&(start, end, _)| extents[end - 1].1 - extents[start].0)
        .fold(0.0_f32, f32::max);
    let fragments = ranges
        .into_iter()
        .map(|(start, end, column)| MulticolTextFragment {
            line_start: range.start + start,
            line_end: range.start + end,
            fragmentainer: column,
            x: context.column_offset_x(column),
            y,
        })
        .collect();
    (fragments, height)
}

/// Whether the `justify-self` of block `id`, or the `justify-items` of its
/// parent for `auto`, places it at a position rather than stretching it: such
/// a block takes its fit-content width (CSS Box Alignment 3 §6.1).
fn justify_self_positions(doc: &Document, cascade: &CascadeResult, id: usize) -> bool {
    use raikiri_style::property::{AlignSelfValue, SelfAlignmentValue};
    let alignment = match cascade.computed[id].justify_self {
        AlignSelfValue::Value(value) => value,
        // The box that lays this one out holds the `justify-items`, past
        // any `display: contents` parent.
        _ => std::iter::successors(doc.parent_of(id), |&parent| doc.parent_of(parent))
            .find(|&parent| doc.nodes[parent].display() != DisplayValue::Contents)
            // `justify-items` does not apply to an inline box.
            .filter(|&parent| doc.nodes[parent].display() != DisplayValue::Inline)
            .map_or(SelfAlignmentValue::Normal, |parent| {
                cascade.computed[parent].justify_items
            }),
    };
    !matches!(
        alignment,
        SelfAlignmentValue::Normal | SelfAlignmentValue::Stretch
    )
}

/// Give `auto`-width blocks outside any multicol container the width of their
/// authored containing block before layout. Descendants of a multicol
/// container are left to the multicol dispatch in [`compute_multicol_layout`],
/// which supplies their used widths, so they are not guessed from a page
/// fallback. A replaced box keeps its natural width (CSS 2.1 §10.3.4). The
/// blocks inside an `auto`-width box that this pass does not project itself
/// (one that shrinks to fit, or leaves room for its margins) are left to layout
/// too: the width of the authored ancestor above such a box is not theirs.
pub(crate) fn prepare_authored_block_widths(
    doc: &mut LayoutSession<'_>,
    cascade: &CascadeResult,
    fallback_width: f32,
) {
    // Only an explicit length, percentage or calculation can seed a
    // containing width. Without one there is no first auto width to project.
    // Rebreaking builds its own facts and still needs the other fields.
    let has_width = cascade.computed.iter().any(|cv| {
        !matches!(cv.width, ComputedLengthPercentageOrAuto::Auto) && !cv.width.is_content_keyword()
    });
    if has_width {
        let ancestors = AncestorFacts::new(doc, cascade, fallback_width);
        for idx in 0..doc.nodes.len() {
            if doc.nodes[idx].kind() != NodeKind::Element {
                continue;
            }
            // Used widths for descendants of a multicol container are supplied by
            // the recursive Taffy seam. Do not pre-project them from cascade
            // fallback widths; that was the source of the nested-width bug.
            if ancestors.multicol_ancestor[idx] {
                continue;
            }
            if ancestors.projected_auto_width[idx]
                && !ancestors.context_root[idx]
                && !ancestors.laid_out_container[idx]
                && let Some(width) = ancestors.authored_containing_width(idx)
            {
                let used_width = if AuthoredBox::new(doc, cascade, idx).is_border_box() {
                    width
                } else {
                    ancestors.content_width[idx]
                };
                doc.record_pass_override(
                    idx,
                    raikiri_layout_style::OwnedPropertyOverride::length(
                        raikiri_layout_style::LengthProperty::Width,
                        ComputedLengthPercentageOrAuto::Px(used_width),
                        true,
                    )
                    .expect("resolved physical multicol width"),
                );
            }
        }
    }
    #[cfg(test)]
    if !has_width {
        let reference = AncestorFacts::new(doc, cascade, fallback_width);
        assert!(
            !reference
                .projected_auto_width
                .iter()
                .any(|&projected| projected)
        );
    }
}

/// Whether a `break-before` / `break-after` value does anything inside a
/// multicol container. A page value (`page`, `left`, `right`, `recto`,
/// `verso`) is ignored there, as Chromium ignores it when it prints, so the
/// box lays out as one without a break value.
pub(crate) fn sets_break_in_columns(value: BreakBetween) -> bool {
    value != BreakBetween::Auto && !value.is_page_value()
}

/// Whether `value` forces a break between columns, rather than avoiding one.
fn forces_break_in_columns(value: BreakBetween) -> bool {
    sets_break_in_columns(value) && !paragraph_group::avoids(value)
}

/// Whether a column break right before `children[at]`, one of the boxes in
/// flow that the columns of `container` place, is avoided: by its own
/// `break-before`, by the `break-after` of the box in flow before it, or by
/// those of the transparent wrappers it starts or the box before it ends,
/// whose children take their place (see [`float_flow_children`]).
fn avoids_break_before(
    tree: &LayoutSession<'_>,
    container: usize,
    children: &[usize],
    at: usize,
) -> bool {
    // Whether `id` is a box in flow, which breaks fall between.
    let in_flow = |id: usize| {
        let node = &tree.nodes[id];
        node.kind() == NodeKind::Element
            && node.is_in_document()
            && !node.is_display_none()
            && node.layout_position() != Position::Absolute
    };
    // `id` and the opened wrappers above it that it is the first (last) box
    // in flow of.
    let chain = |id: usize, first: bool| {
        std::iter::successors(Some(id), move |&id| {
            let parent = tree
                .parent_of(id)
                .filter(|&parent| parent != container && is_transparent_wrapper(tree, parent))?;
            let mut boxes = flow_children(tree, parent)
                .into_iter()
                .filter(|&held| in_flow(held));
            let edge = if first {
                boxes.next()
            } else {
                boxes.next_back()
            };
            (edge == Some(id)).then_some(parent)
        })
    };
    in_flow(children[at])
        && (chain(children[at], true)
            .any(|id| paragraph_group::avoids(tree.nodes[id].break_before))
            || children[..at]
                .iter()
                .rev()
                .find(|&&before| in_flow(before))
                .is_some_and(|&before| {
                    chain(before, false)
                        .any(|id| paragraph_group::avoids(tree.nodes[id].break_after))
                }))
}

#[cfg(test)]
mod tests;
