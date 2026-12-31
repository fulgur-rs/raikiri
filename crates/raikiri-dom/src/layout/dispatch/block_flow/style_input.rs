//! Capture the fields project block primitives read through real style queries.

use crate::layout::{context::LayoutSession, style_views::ReadRole};
use raikiri_layout_style::values::{BoxGenerationMode, Clear, Display, Float};
use raikiri_layout_style::{BoxStyle, LayoutStyleView};

pub(crate) fn container(tree: &LayoutSession<'_>, idx: usize) -> BoxStyle {
    tree.reduced_block_style(
        idx,
        tree.query_style(idx, ReadRole::BlockContainer),
        materialize,
    )
}

pub(crate) fn child(tree: &LayoutSession<'_>, idx: usize) -> BoxStyle {
    child_from_view(tree, idx, tree.query_style(idx, ReadRole::BlockItem))
}

// Block flow only needs the generation mode for a hidden child.
pub(super) fn visible_child(tree: &LayoutSession<'_>, idx: usize) -> Option<BoxStyle> {
    let view = tree.query_style(idx, ReadRole::BlockItem);
    (view.box_generation_mode() != BoxGenerationMode::None)
        .then(|| child_from_view(tree, idx, view))
}

fn child_from_view(tree: &LayoutSession<'_>, idx: usize, view: LayoutStyleView<'_>) -> BoxStyle {
    let mut style = tree.reduced_block_style(idx, view, materialize);
    if tree.line_left_is_at_bottom(idx) {
        style.float = match style.float {
            Float::Left => Float::Right,
            Float::Right => Float::Left,
            other => other,
        };
        style.clear = match style.clear {
            Clear::Left => Clear::Right,
            Clear::Right => Clear::Left,
            other => other,
        };
    }
    style
}

/// The box's own style with no role context, reduced to the fields that
/// block primitives and leaf sizing read, for callers that adjust a local copy
/// before sizing a leaf.
pub(crate) fn physical(tree: &LayoutSession<'_>, idx: usize) -> BoxStyle {
    tree.reduced_physical_style(idx, materialize)
}

fn materialize(query: LayoutStyleView<'_>) -> BoxStyle {
    // Primitives distinguish only hidden, block and non-block display here.
    let display = if query.box_generation_mode() == BoxGenerationMode::None {
        Display::None
    } else if query.is_block() {
        Display::Block
    } else {
        Display::Flex
    };
    BoxStyle {
        display,
        item_is_table: query.is_table(),
        item_is_replaced: query.is_replaced(),
        item_is_compressible_replaced: query.is_compressible_replaced(),
        item_avoids_floats: query.avoids_floats(),
        box_sizing: query.box_sizing(),
        direction: query.direction(),
        overflow: query.overflow(),
        contain: query.contain(),
        position: query.position(),
        inset: query.inset(),
        size: query.size(),
        min_size: query.min_size(),
        max_size: query.max_size(),
        aspect_ratio: query.block_aspect_ratio(),
        margin: query.margin(),
        padding: query.padding(),
        border: query.border(),
        float: query.float(),
        clear: query.clear(),
        justify_items: query.justify_items(),
        align_content: query.bridge_align_content(),
        align_self: query.static_position_align_self(),
        justify_self: query.static_position_justify_self(),
    }
}
