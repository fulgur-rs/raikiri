//! Intrinsic sizing keywords and `stretch` on `min-width`, `max-width`,
//! `min-height` and `max-height` (CSS Sizing 3 §4 and §5, CSS Sizing 4 §5.1).
//!
//! Taffy's `min_size` and `max_size` hold lengths, percentages and `calc()`,
//! not the keywords. The bridge therefore leaves them `auto` and records each
//! keyword in [`ContentLimits`]; [`with_content_limits`] measures the box it
//! names when the box is laid out and puts the resulting lengths in the style
//! for the duration of that layout. Every algorithm that clamps the box to its
//! `min_size` and `max_size` then reads the sizes the keywords stand for.
//!
//! `stretch` needs no measure: it is the room the containing block offers, less
//! the margins of the box, which is what `width: stretch` and `height: stretch`
//! fill. Where that room is indefinite the keyword has no effect, as a
//! percentage that cannot resolve has none: a minimum is `0` and a maximum is
//! `none`.

use raikiri_layout_style::values::{
    AlignContentKeyword, AlignItems, BoxSizing, Dimension, Display, ExpandedDimension,
    ExpandedLengthPercentageAuto, LengthIdentity, LengthPercentage, LengthPercentageAuto,
    MaybeResolve, Position, ResolveOrZero,
};
use std::collections::{HashMap, HashSet};

use crate::layout::context::LayoutSession;
use crate::layout::dispatch::fit_content_room;
use crate::layout::dispatch::intrinsic_scopes::with_saved_probe_caches;
use crate::layout::ifc::boxes::{box_sizing_adjustment, box_sizing_height_adjustment};
use crate::layout::protocol::{
    AvailableSpace, LayoutInput, LayoutOutput, NodeId, RequestedAxis, RunMode, SizingMode,
};
use crate::layout::style_views::ReadRole;
use crate::layout::taffy_adapter::algorithms::baseline_lines::SAME_EDGE;
use crate::layout::taffy_adapter::{LayoutCache, columns_have_no_content_minimum};
use crate::node::FormattingContext;
use crate::node::arena::BoxKey;
use raikiri_layout_geometry::{Line, Size};
use raikiri_layout_style::BoxStyle as Style;
use raikiri_layout_style::{LayoutStyleView, LengthProperty, OwnedPropertyOverride};
use raikiri_style::property::{ColumnFillValue, PositionValue, TableLayoutValue};

/// The `min-*` and `max-*` sizes of a box that are intrinsic sizing keywords
/// (`min-content`, `max-content`, `fit-content`, `fit-content(<length-percentage>)`)
/// or `stretch`, as the keyword [`Dimension`]s the `width` bridge produces. A
/// size that is no such keyword is `auto` here; Taffy's style carries every
/// other size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ContentLimits {
    pub min: Size<Dimension>,
    pub max: Size<Dimension>,
}

impl ContentLimits {
    pub(crate) const NONE: Self = Self {
        min: Size::splat(Dimension::auto()),
        max: Size::splat(Dimension::auto()),
    };

    fn has_width(&self) -> bool {
        !self.min.width.is_auto() || !self.max.width.is_auto()
    }

    fn has_height(&self) -> bool {
        !self.min.height.is_auto() || !self.max.height.is_auto()
    }

    /// These limits without the `stretch` widths, which a parent that places
    /// the box beside floats resolves in the room it finds there.
    fn without_stretch_widths(mut self) -> Self {
        for width in [&mut self.min.width, &mut self.max.width] {
            if is_stretch(*width) {
                *width = Dimension::auto();
            }
        }
        self
    }
}

/// Whether `dimension` is the `stretch` keyword.
fn is_stretch(dimension: Dimension) -> bool {
    matches!(dimension.expand(), ExpandedDimension::Stretch)
}

/// Whether node `idx`, whose keyword sizes are `limits`, is laid out with
/// them resolved. The measures below lay the box out again; they see the style
/// without the limits.
fn applies(tree: &LayoutSession<'_>, idx: usize, limits: &ContentLimits) -> bool {
    let context = tree.nodes[idx].formatting_context;
    *limits != ContentLimits::NONE
        && !is_table_content_limits(tree, idx)
        && !tree.context.content_limit_probes.contains(&idx)
        && !is_oof_box(tree, idx)
        && matches!(
            context,
            FormattingContext::Block
                | FormattingContext::Inline
                | FormattingContext::Flex
                | FormattingContext::Grid
                | FormattingContext::Multicol
        )
}

fn is_oof_box(tree: &LayoutSession<'_>, idx: usize) -> bool {
    tree.nodes[idx].fixed_position
        || matches!(
            *tree.nodes[idx].position(),
            PositionValue::Absolute | PositionValue::Fixed
        )
}

fn is_table_content_limits(tree: &LayoutSession<'_>, idx: usize) -> bool {
    crate::layout::dispatch::is_table_box(tree.nodes[idx].display())
}

fn is_replaced_content(tree: &LayoutSession<'_>, idx: usize) -> bool {
    crate::paint_rules::is_replaced_element(tree.document, idx)
}

/// Whether `idx` has intrinsic min/max sizes that its flex/grid parent must
/// resolve before the parent algorithm reads the child's style.
fn applies_to_parent_item(tree: &LayoutSession<'_>, idx: usize, limits: &ContentLimits) -> bool {
    *limits != ContentLimits::NONE
        && !is_table_content_limits(tree, idx)
        && !tree.context.content_limit_probes.contains(&idx)
}

fn is_flex_grid_container(tree: &LayoutSession<'_>, idx: usize) -> bool {
    matches!(
        tree.nodes[idx].formatting_context,
        FormattingContext::Flex | FormattingContext::Grid
    )
}

fn is_flex_grid_item(tree: &LayoutSession<'_>, idx: usize) -> bool {
    tree.nodes[idx].parent.is_some_and(|parent| {
        matches!(
            tree.nodes[parent].formatting_context,
            FormattingContext::Flex | FormattingContext::Grid
        )
    })
}

fn neutral_size_overrides(properties: &[LengthProperty]) -> Vec<OwnedPropertyOverride> {
    properties
        .iter()
        .map(|&property| {
            OwnedPropertyOverride::length(
                property,
                raikiri_style::ComputedLengthPercentageOrAuto::Auto,
                false,
            )
            .expect("neutral sizing property")
        })
        .collect()
}

fn with_size_overrides<R>(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    entries: Vec<OwnedPropertyOverride>,
    f: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    let key = tree.nodes.box_key(idx).expect("live content-limit box");
    tree.with_overrides(entries.into_iter().map(|entry| (key, entry)).collect(), f)
}

fn push_size_overrides(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    entries: Vec<OwnedPropertyOverride>,
) {
    let key = tree.nodes.box_key(idx).expect("live content-limit box");
    tree.push_overrides(entries.into_iter().map(|entry| (key, entry)).collect());
}

/// Forget the measures that an override of the boxes `changed`, pushed or
/// undone outside every layout that resolves keyword sizes, may change.
///
/// A measure of a box is a layout of the box and what it holds, so it reads
/// the styles of the box and of the boxes inside it, and some of the style of
/// the box it is laid out in. A change of `changed` reaches the measures of
/// the boxes it is in or is, and of the boxes laid out in it.
pub(crate) fn forget_measures_around(tree: &mut LayoutSession<'_>, changed: &[usize]) {
    if tree.context.content_limit_depth != 0
        || tree.context.content_limit_measures.is_empty()
        || changed.is_empty()
    {
        return;
    }
    let mut containing = HashSet::new();
    for &node in changed {
        containing.extend(tree.inclusive_ancestors(node));
        let mut layout_parent = tree.taffy_parent_of(node);
        while let Some(parent) = layout_parent {
            containing.insert(parent);
            layout_parent = tree.taffy_parent_of(parent);
        }
    }
    let changed: HashSet<usize> = changed.iter().copied().collect();
    let mut measures = std::mem::take(&mut tree.context.content_limit_measures);
    measures.retain(|key, _| {
        if containing.contains(&key.node) {
            return false;
        }
        // The box it is laid out in, and any box between the two that lends
        // it no box of its own (`display: contents`).
        let parent = tree.taffy_parent_of(key.node);
        !tree
            .ancestors(key.node)
            .take_while(|&ancestor| Some(ancestor) != parent)
            .chain(parent)
            .any(|ancestor| changed.contains(&ancestor))
    });
    tree.context.content_limit_measures = measures;
}

/// Run `f`, a layout that resolves keyword sizes, with the measures of the
/// boxes inside it remembered.
///
/// A box measured for its keyword sizes lays its contents out again for each
/// measure, and the boxes inside it do the same, so without the memory the
/// work doubles with every level of boxes that carry keyword sizes.
///
/// The measures outlive the layout: every layout of a container with such
/// items measures them again, and a chain of nested containers would measure
/// the innermost boxes once for each container above them. A measure stays
/// for as long as nothing it depends on changes outside these layouts, see
/// [`forget_measures_around`], and until the root is laid out again. A
/// measure taken while one of these layouts overrides a style for something
/// other than a measure, or inside a fragmentainer or a percentage-basis
/// scope, holds a state the next layout may not set up again, so it lasts
/// only until the outermost of these layouts ends.
fn scoped<R>(tree: &mut LayoutSession<'_>, f: impl FnOnce(&mut LayoutSession<'_>) -> R) -> R {
    tree.context.content_limit_depth += 1;
    let checkpoint = tree.override_checkpoint();
    let probe_depth = tree.context.content_limit_probes.len();
    let inline_measure_depth = tree.context.inline_limit_measures.len();
    let height_basis_depth = tree.context.content_limit_percentage_height_bases.len();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(tree)));
    tree.restore_overrides_to(checkpoint);
    tree.context.content_limit_probes.truncate(probe_depth);
    tree.context
        .inline_limit_measures
        .truncate(inline_measure_depth);
    tree.context
        .content_limit_percentage_height_bases
        .truncate(height_basis_depth);
    if result.is_err() {
        tree.layout_dirty = true;
        tree.context.content_limit_measures.clear();
    }
    tree.context.content_limit_depth -= 1;
    if tree.context.content_limit_depth == 0 {
        for key in std::mem::take(&mut tree.context.content_limit_transient_measures) {
            tree.context.content_limit_measures.remove(&key);
        }
    }
    match result {
        Ok(value) => value,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Lay out node `node_id` with `dispatch` after resolving its keyword `min-*`
/// and `max-*` sizes to lengths for the room `inputs` offers it.
///
/// The widths the keywords stand for are the min-content and max-content
/// widths of the box, measured without its `width`, `min-width` and
/// `max-width`; the heights are its automatic height at the width the limits
/// leave it. Both are border-box sizes and become the box-sizing box the
/// style names.
pub(super) fn with_content_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    dispatch: impl FnOnce(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let idx = usize::from(node_id);
    let limits = tree.nodes[idx].content_limits();
    if !applies(tree, idx, &limits) {
        return dispatch(tree, node_id, inputs);
    }
    if resolves_on_vertical_axes(tree, idx) {
        return scoped(tree, |tree| {
            with_vertical_content_limits(tree, node_id, limits, inputs, dispatch)
        });
    }
    scoped(tree, |tree| {
        // Resolve height only after the width bounds have been published.
        let mut inputs = inputs;
        let has_width =
            limits.has_width() || (is_replaced_content(tree, idx) && limits.has_height());
        let width = if has_width {
            resolved_width_bounds(tree, node_id, &limits, &inputs)
        } else {
            Bounds::default()
        };
        let adjustment = box_sizing_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
        with_size_overrides(tree, idx, width.overrides(true, adjustment), |tree| {
            if has_width && let Some(known) = inputs.known_dimensions.width {
                let known = width.apply(known);
                inputs.known_dimensions.width = Some(known);
                inputs.available_space.width = AvailableSpace::Definite(known);
            }
            let height = if limits.has_height() {
                resolved_height_bounds(tree, node_id, &limits, &inputs, width)
            } else {
                Bounds::default()
            };
            let adjustment =
                box_sizing_height_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
            with_size_overrides(tree, idx, height.overrides(false, adjustment), |tree| {
                inputs.known_dimensions.height = inputs
                    .known_dimensions
                    .height
                    .map(|known| height.apply(known));
                dispatch(tree, node_id, inputs)
            })
        })
    })
}

/// Whether the keyword limits of the box `idx` are resolved on vertical axes:
/// it is laid out on the axes of a vertical writing mode, flex and grid
/// containers included.
fn resolves_on_vertical_axes(tree: &LayoutSession<'_>, idx: usize) -> bool {
    super::block_right_to_left(tree, idx).is_some()
}

/// [`with_content_limits`] for a box laid out on vertical axes, whose physical
/// height is its inline size and whose physical width is its block size (CSS
/// Writing Modes 4 §6.2). A keyword `min-height` or `max-height` stands for
/// the min-content or max-content inline size of the box, or the room it is
/// offered within those for `fit-content`, as a keyword `width` of a
/// horizontal box does; a keyword `min-width` or `max-width` stands for its
/// automatic block size at the inline size the height limits leave it (CSS
/// Sizing 3 §5.1). The inline axis is resolved first.
fn with_vertical_content_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: ContentLimits,
    mut inputs: LayoutInput,
    dispatch: impl FnOnce(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let idx = usize::from(node_id);
    // A vertical paragraph root that holds the inline size of the box within
    // these limits has resolved them in the room it has, which the size it
    // gives the box no longer shows.
    let from_parent = (tree.context.inline_limits_from_parent.last())
        .filter(|(node, _)| *node == idx)
        .map(|&(_, (min, max))| Bounds { min, max });
    let height = match from_parent {
        Some(bounds) => bounds,
        None => vertical_inline_bounds(tree, node_id, &limits, &inputs, None),
    };
    let adjustment =
        box_sizing_height_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
    with_size_overrides(tree, idx, height.overrides(false, adjustment), |tree| {
        if let Some(known) = inputs.known_dimensions.height {
            let known = height.apply(known);
            inputs.known_dimensions.height = Some(known);
            inputs.available_space.height = AvailableSpace::Definite(known);
        }
        let width = vertical_block_bounds(tree, node_id, &limits, &inputs);
        let adjustment = box_sizing_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
        with_size_overrides(tree, idx, width.overrides(true, adjustment), |tree| {
            inputs.known_dimensions.width = inputs
                .known_dimensions
                .width
                .map(|known| width.apply(known));
            dispatch(tree, node_id, inputs)
        })
    })
}

/// The border-box heights the keyword `min-height` and `max-height` of the
/// vertical box `node_id` stand for: its min-content and max-content inline
/// sizes, measured without its `height`, `min-height` and `max-height`, and
/// for `fit-content` the room `inputs` offer it within those.
fn vertical_inline_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
    room: Option<f32>,
) -> Bounds {
    let idx = usize::from(node_id);
    let measure = |tree: &mut LayoutSession<'_>, space| {
        let mut along = *inputs;
        along.run_mode = RunMode::ComputeSize;
        along.sizing_mode = SizingMode::InherentSize;
        along.axis = RequestedAxis::Both;
        along.known_dimensions = Size::NONE;
        along.known_dimensions_are_definite = Size {
            width: false,
            height: false,
        };
        along.available_space.height = space;
        along.vertical_margins_are_collapsible = Line::FALSE;
        let key = MeasureKey::new(tree, idx, false, &along, Bounds::default(), None);
        use LengthProperty::*;
        // A flex or grid container measures its inline size without its
        // block-axis limits but at its stated block size, which a column
        // container wraps its lines in: a wrapping column of items is as tall
        // as its lines side by side are wide at that size.
        let properties: &[LengthProperty] = if is_flex_grid_container(tree, idx) {
            &[Height, MinHeight, MaxHeight, MinWidth, MaxWidth]
        } else {
            &[Height, MinHeight, MaxHeight]
        };
        let mut entries = neutral_size_overrides(properties);
        // A keyword the box states with a ratio stands for the inline size
        // the ratio gives its block size, whatever its content holds (CSS
        // Sizing 4 §5.1), as `automatic_height` finds for a horizontal box.
        // The automatic minimum of a flex item keeps the size of its content.
        let own = tree.nodes[idx].content_limits();
        let authored = |size: Dimension| !size.is_auto() && !is_stretch(size);
        let style = tree.physical_style(idx);
        if (authored(own.min.height) || authored(own.max.height))
            && let Some(ratio) = style.stated_aspect_ratio()
        {
            if style.block_aspect_ratio().is_none() {
                entries.push(OwnedPropertyOverride::aspect_ratio(Some(ratio)));
            }
            entries.push(zero_length(MinHeight));
        }
        tree.context.inline_limit_measures.push(idx);
        let size = probe(tree, node_id, key, along, entries);
        tree.context.inline_limit_measures.pop();
        size
    };
    let wrapping_column = tree.nodes[idx].layout_display() == Display::Flex && {
        let style = tree.physical_style(idx);
        style.flex_wraps() && !style.flex_direction_is_row()
    };
    // A wrapping column container measured at min-content room is as tall as
    // at its stated width, which its lines share; its min-content inline size
    // is that of its tallest item, as if each item had a line of its own.
    // A container whose items cannot be measured on their own leaves the
    // keywords that stand for that size unresolved.
    let min_content = |tree: &mut LayoutSession<'_>| {
        if wrapping_column {
            tallest_item_inline_size(tree, node_id, inputs)
        } else {
            Some(measure(tree, AvailableSpace::MinContent))
        }
    };
    let mut resolved = [None, None];
    for (slot, keyword) in resolved
        .iter_mut()
        .zip([limits.min.height, limits.max.height])
    {
        let expanded = keyword.expand();
        *slot = match expanded {
            ExpandedDimension::Stretch => stretch_limit_height(tree, idx, inputs),
            ExpandedDimension::MinContent => min_content(tree),
            ExpandedDimension::MaxContent => Some(measure(tree, AvailableSpace::MaxContent)),
            ExpandedDimension::FitContent
            | ExpandedDimension::FitContentPx(_)
            | ExpandedDimension::FitContentPercent(_)
            | ExpandedDimension::FitContentCalc(_) => {
                // The limit of `fit-content(<length-percentage>)` stands in
                // for the room the parent offers, which the margins of the box
                // take from. A vertical box out of a vertical flow is offered
                // a definite inline size; one that is not keeps its
                // max-content size.
                let offered = room.unwrap_or_else(|| {
                    let margins = stretch_margins(tree, idx, inputs.parent_size.width, false);
                    (inputs.available_space.height.into_option())
                        .map_or(f32::INFINITY, |room| room - margins)
                });
                let room = fit_content_room(tree, idx, expanded, inputs.parent_size.height, false)
                    .unwrap_or(offered);
                let max_content = measure(tree, AvailableSpace::MaxContent);
                min_content(tree).map(|minimum| max_content.min(room).max(minimum))
            }
            _ => None,
        };
    }
    Bounds {
        min: resolved[0],
        max: resolved[1],
    }
}

/// The border-box height of the vertical flex container `node_id` at the
/// min-content inline size of its tallest in-flow item, with the inline
/// margins of the item: the min-content inline size of a container that wraps
/// its items onto lines down its inline axis. `inputs` are those the
/// container is measured with; its percentage padding refers to their width.
///
/// Each item is measured on its own, as browsers measure it for this size: a
/// size or limit that refers to the container counts as `auto`, since the
/// container's size is what the measure decides, and an item on horizontal
/// axes takes the height its lines have at its own width. `None` under size
/// containment or when the container has a ratio, which leave the items out
/// of its size.
fn tallest_item_inline_size(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: &LayoutInput,
) -> Option<f32> {
    let idx = usize::from(node_id);
    let containment = tree.nodes[idx].size_containment;
    if containment.width
        || containment.height
        || tree.physical_style(idx).stated_aspect_ratio().is_some()
    {
        return None;
    }
    let items: Vec<NodeId> = tree
        .child_ids(node_id)
        .filter(|&item| {
            let child = usize::from(item);
            !tree.nodes[child].is_display_none() && !is_oof_box(tree, child)
        })
        .collect();
    let basis = inputs.parent_size.width;
    let style = tree.physical_style(idx);
    let padding = style.padding().resolve_or_zero(basis);
    let border = style.border().resolve_or_zero(basis);
    let edges = padding.top + padding.bottom + border.top + border.bottom;
    let mut tallest = 0.0_f32;
    for item in items {
        let along = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size::NONE,
            known_dimensions_are_definite: Size {
                width: false,
                height: false,
            },
            parent_size: Size::NONE,
            available_space: Size {
                width: AvailableSpace::MaxContent,
                height: AvailableSpace::MinContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let height = tree
            .compute_child_layout_with_block_ctx(item, along, None)
            .size
            .height;
        // A percentage margin refers to the size of the container, which
        // this measure decides: it counts for nothing here.
        let margin = tree
            .physical_style(usize::from(item))
            .margin()
            .resolve_or_zero(None);
        tallest = tallest.max(height + margin.top + margin.bottom);
    }
    Some(tallest + edges)
}

/// The border-box widths the keyword `min-width` and `max-width` of the
/// vertical box `node_id` stand for: along its block axis every intrinsic
/// keyword is its automatic width at the height `inputs` give it, and
/// `stretch` is the room it would stretch to.
fn vertical_block_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> Bounds {
    let idx = usize::from(node_id);
    if (!limits.min.width.is_auto() || !limits.max.width.is_auto())
        && let Some(extent) = wrapped_column_extent(tree, idx, inputs)
    {
        let bound = |tree: &LayoutSession<'_>, size: Dimension| {
            if is_stretch(size) {
                stretch_width(tree, idx, inputs)
            } else {
                (!size.is_auto()).then_some(extent)
            }
        };
        return Bounds {
            min: bound(tree, limits.min.width),
            max: bound(tree, limits.max.width),
        };
    }
    // Browsers measure an intrinsic keyword along the block axis of a flex
    // container whose main axis is its inline axis at the block size it
    // states, which the line stretches to fill, and so leave such a container
    // that size. A grid container keeps a stated size against a keyword
    // maximum, `width:300px;max-width:min-content` stays 300px wide, but grows
    // to the block size of its content for a keyword minimum. Those keywords
    // that leave the stated size are left unresolved here. Without a stated
    // size, as when a flex line grows or shrinks the box, the keywords stand
    // for the block size of its content.
    let keyword = |size: Dimension| !size.is_auto() && !is_stretch(size);
    let (line, keeps_maximum) = definite_size_limits(
        tree,
        idx,
        false,
        inputs,
        [keyword(limits.min.width), keyword(limits.max.width)],
    );
    let measured = (keyword(limits.min.width) && line.is_none()
        || keyword(limits.max.width) && !keeps_maximum)
        .then(|| {
            let mut along = *inputs;
            along.run_mode = RunMode::ComputeSize;
            along.axis = RequestedAxis::Both;
            along.known_dimensions.width = None;
            along.known_dimensions_are_definite.width = false;
            along.vertical_margins_are_collapsible = Line::FALSE;
            let percentage_height_basis = (is_oof_box(tree, idx) || is_flex_grid_item(tree, idx))
                .then(|| content_percentage_height_basis(tree, idx, inputs))
                .flatten();
            let key = MeasureKey::new(
                tree,
                idx,
                true,
                &along,
                Bounds::default(),
                percentage_height_basis,
            );
            if let Some(height) = percentage_height_basis {
                tree.context
                    .content_limit_percentage_height_bases
                    .push((idx, height));
            }
            use LengthProperty::*;
            let mut entries = neutral_size_overrides(&[Width, MinWidth, MaxWidth]);
            let room = repetition_room(
                tree,
                idx,
                false,
                inputs.parent_size.width,
                inputs.parent_size.width,
            )
            .map(|(entry, room)| {
                entries.push(entry);
                room
            });
            let width = probe(tree, node_id, key, along, entries);
            let width = past_repetition_room(tree, idx, false, inputs, width, room);
            if percentage_height_basis.is_some() {
                tree.context.content_limit_percentage_height_bases.pop();
            }
            width
        });
    let bound = |tree: &LayoutSession<'_>, size: Dimension, maximum: bool| {
        if is_stretch(size) {
            stretch_width(tree, idx, inputs)
        } else if size.is_auto() || maximum && keeps_maximum {
            None
        } else if maximum {
            measured
        } else {
            line.or(measured)
        }
    };
    Bounds {
        min: bound(tree, limits.min.width, false),
        max: bound(tree, limits.max.width, true),
    }
}

/// What the definite size of the flex or grid container `idx` along its
/// physical height (`height`) or width makes of a keyword minimum, when
/// `minimum` asks for one, and whether it keeps that size against a keyword
/// `maximum`.
///
/// Browsers measure an intrinsic keyword along the block axis of such a
/// container at that size. A flex container whose main axis is its inline axis
/// stretches the items that align with `stretch` or `normal` to fill its single
/// line, and so keeps the size against a maximum when one of its items does.
/// Its minimum is then the extent the margin boxes of its items reach in a line
/// of that size, as laid out at the size `inputs` give it: a stretched item
/// fills the line but still keeps its own minimum, padding, border and
/// margins, and the others keep their own size; across a vertical line, only
/// one whose items all stretch keeps the size against a minimum. A grid
/// container stretches
/// its rows with an `auto` maximum to fill the size under `align-content:
/// normal` or `stretch`, but still grows to the size of its content, and so
/// keeps the size against a maximum when one of the rows the grid algorithm
/// places its items in is such a row, leaving out the `auto-fit` rows that
/// collapse for want of an item. Without a keyword to resolve there is
/// no need to lay the items out.
fn definite_size_limits(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    height: bool,
    inputs: &LayoutInput,
    [minimum, maximum]: [bool; 2],
) -> (Option<f32>, bool) {
    use raikiri_layout_style::values::AlignContentKeyword;
    if !has_definite_size(tree, idx, height) {
        return (None, false);
    }
    if tree.nodes[idx].layout_display() != Display::Flex {
        let aligned = matches!(
            tree.physical_style(idx).align_content().keyword,
            AlignContentKeyword::Normal | AlignContentKeyword::Stretch
        );
        let rows_stretch = maximum && aligned && {
            let report =
                grid_report_on_own_axes(tree, idx, with_stated_size(tree, idx, height, *inputs));
            let spanned = report
                .items()
                .map(|lines| usize::from(lines.row_start) - 1..usize::from(lines.row_end) - 1)
                .collect::<Vec<_>>();
            crate::layout::taffy_adapter::RowSizing::of(
                &tree.physical_style(idx),
                report.row_counts(),
            )
            .any_stretches(&spanned)
        };
        return (None, rows_stretch);
    }
    let style = tree.physical_style(idx);
    if !style.flex_direction_is_row() || style.flex_wraps() {
        return (None, false);
    }
    // The main axis is the inline axis: across it lies the physical height of
    // a horizontal container and the physical width of a vertical one.
    let items = tree
        .child_ids(NodeId::from(idx))
        .map(usize::from)
        .filter(|&child| !tree.nodes[child].is_display_none() && !is_oof_box(tree, child))
        .collect::<Vec<_>>();
    let stretches = items
        .iter()
        .map(|&item| {
            let item_style = tree.physical_style(item);
            let size = item_style.size();
            let across = if height { size.height } else { size.width };
            across.is_auto() && alignment_stretches(&style, &item_style, height)
        })
        .collect::<Vec<_>>();
    if !stretches.contains(&true) {
        return (None, false);
    }
    // The layout of a vertical line does not clamp its stretched items to it,
    // so there only a line whose items all stretch is known to keep its size.
    if !height {
        let all = stretches.iter().all(|&stretched| stretched);
        return ((minimum && all).then_some(0.0), true);
    }
    let line = minimum.then(|| {
        let parent_width = inputs.parent_size.width.unwrap_or(0.0);
        let style = tree.physical_style(idx);
        let edges = (style.padding().resolve_or_zero(Some(parent_width))
            + style.border().resolve_or_zero(Some(parent_width)))
        .sum_axes();
        let edges = edges.height;
        let layouts = crate::layout::taffy_adapter::algorithms::flex_item_layouts(
            tree,
            NodeId::from(idx),
            *inputs,
        );
        let outer = layouts
            .iter()
            .filter(|(child, _)| items.contains(child))
            .map(|(_, layout)| {
                let margins = layout.margin.sum_axes();
                layout.size.height + margins.height
            })
            .fold(0.0, f32::max);
        outer + edges
    });
    (line, true)
}

/// The report of the grid algorithm for the grid container `idx`, run on the
/// axes of its own writing mode as its layout runs, for `inputs` on physical
/// axes.
fn grid_report_on_own_axes(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    inputs: LayoutInput,
) -> crate::layout::taffy_adapter::GridInfo {
    use crate::layout::taffy_adapter::algorithms::grid_report;
    if !resolves_on_vertical_axes(tree, idx) {
        return grid_report(tree, NodeId::from(idx), inputs);
    }
    let mut report = None;
    tree.compute_on_own_axes(NodeId::from(idx), inputs, |tree, node_id, inputs| {
        report = Some(grid_report(tree, node_id, inputs));
        LayoutOutput::HIDDEN
    });
    report.expect("the grid algorithm ran on its own axes")
}

/// `inputs` with the size that the rows of the grid container `idx` repeat
/// to fill along its physical height (`height`) or width known, when they
/// leave it unknown (see [`repetition_room`]), so that the rows repeat as
/// often as in its layout.
fn with_stated_size(
    tree: &LayoutSession<'_>,
    idx: usize,
    height: bool,
    mut inputs: LayoutInput,
) -> LayoutInput {
    let basis = if height {
        inputs.parent_size.height
    } else {
        inputs.parent_size.width
    };
    let Some((_, room)) = repetition_room(tree, idx, height, basis, inputs.parent_size.width)
    else {
        return inputs;
    };
    let (known, definite) = if height {
        (
            &mut inputs.known_dimensions.height,
            &mut inputs.known_dimensions_are_definite.height,
        )
    } else {
        (
            &mut inputs.known_dimensions.width,
            &mut inputs.known_dimensions_are_definite.width,
        )
    };
    if known.is_none() {
        *known = Some(room);
        *definite = true;
    }
    inputs
}

/// The size along the physical height (`height`) or width of the grid
/// container `idx` whose rows repeat to fill its block size, which a measure
/// of its content takes as its maximum in place of its sizes, so that the
/// rows repeat as often as in its layout: the override, and the size as a
/// border-box size.
///
/// How many times `repeat(auto-fill, ...)` or `repeat(auto-fit, ...)` repeats
/// follows the definite size of the container within its definite minimum
/// and maximum, or else its definite maximum size (CSS Grid 1 §7.2.3.2), and
/// browsers count the repetitions so before they measure the content for an
/// intrinsic keyword: `height: 100px; max-height: min-content` keeps ten rows
/// of `repeat(auto-fill, 10px)`, and so 100px. `basis` is what a percentage
/// size resolves against, and `parent_width` what percentage padding does.
fn repetition_room(
    tree: &LayoutSession<'_>,
    idx: usize,
    height: bool,
    basis: Option<f32>,
    parent_width: Option<f32>,
) -> Option<(OwnedPropertyOverride, f32)> {
    if tree.nodes[idx].layout_display() != Display::Grid {
        return None;
    }
    let style = tree.physical_style(idx);
    // The rows run along the physical width of a vertical grid.
    if height == resolves_on_vertical_axes(tree, idx)
        || !crate::layout::taffy_adapter::RowSizing::repeat_to_fill(&style)
    {
        return None;
    }
    let (size, minimum, maximum) = if height {
        (
            style.size().height,
            style.min_size().height,
            style.max_size().height,
        )
    } else {
        (
            style.size().width,
            style.min_size().width,
            style.max_size().width,
        )
    };
    let maximum = maximum.maybe_resolve(basis);
    let room = match size.maybe_resolve(basis) {
        Some(size) => {
            let size = maximum.map_or(size, |maximum| size.min(maximum));
            minimum
                .maybe_resolve(basis)
                .map_or(size, |minimum| size.max(minimum))
        }
        None => maximum?,
    }
    .max(0.0);
    let edges = if style.box_sizing() == BoxSizing::ContentBox {
        let edges = (style.padding().resolve_or_zero(parent_width)
            + style.border().resolve_or_zero(parent_width))
        .sum_axes();
        if height { edges.height } else { edges.width }
    } else {
        0.0
    };
    let property = if height {
        LengthProperty::MaxHeight
    } else {
        LengthProperty::MaxWidth
    };
    Some((px_length(property, room), room + edges))
}

/// `measured`, the border-box size along the physical height (`height`) or
/// width of the grid container `idx` that a measure capped at `room` (see
/// [`repetition_room`]) found, or the size its rows reach at that room when
/// the cap may have cut them: rows past the repeated ones, as implicit rows
/// that items are placed in, still count.
fn past_repetition_room(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    height: bool,
    inputs: &LayoutInput,
    measured: f32,
    room: Option<f32>,
) -> f32 {
    let Some(room) = room.filter(|&room| measured >= room - 0.01) else {
        return measured;
    };
    let mut at_room = *inputs;
    at_room.run_mode = RunMode::ComputeSize;
    if height {
        at_room.known_dimensions.height = Some(room);
        at_room.known_dimensions_are_definite.height = true;
    } else {
        at_room.known_dimensions.width = Some(room);
        at_room.known_dimensions_are_definite.width = true;
    }
    let report = grid_report_on_own_axes(tree, idx, at_room);
    let style = tree.physical_style(idx);
    let parent_width = inputs.parent_size.width;
    let edges = (style.padding().resolve_or_zero(parent_width)
        + style.border().resolve_or_zero(parent_width))
    .sum_axes();
    let edges = if height { edges.height } else { edges.width };
    report
        .row_extent()
        .map_or(measured, |extent| measured.max(extent + edges))
}

/// Whether the flex or grid container `idx` has a size along its physical
/// height (`height`) or width that does not come from its content: a stated
/// size, a `stretch` size, the size between two insets of an out-of-flow box,
/// or the size across a flex line or along a grid area that its parent
/// stretches it to. A size along the main axis of a parent flex container
/// comes from the flex line, which grows or shrinks the box from its content.
fn has_definite_size(tree: &LayoutSession<'_>, idx: usize, height: bool) -> bool {
    use raikiri_layout_style::values::AlignItemsKeyword;
    if !is_flex_grid_container(tree, idx) {
        return false;
    }
    let item = tree.physical_style(idx);
    let oof = is_oof_box(tree, idx);
    let parent = tree.taffy_parent_of(idx).filter(|_| !oof);
    // The axes of a parent in a vertical writing mode are turned: its rows and
    // its block axis run along the physical width.
    let vertical_parent =
        parent.is_some_and(|parent| super::block_right_to_left(tree, parent).is_some());
    let flex_parent = parent.filter(|&parent| tree.nodes[parent].layout_display() == Display::Flex);
    let main_is_width = flex_parent
        .map(|parent| tree.physical_style(parent).flex_direction_is_row() != vertical_parent);
    if main_is_width.is_some_and(|main_is_width| main_is_width != height) {
        return false;
    }
    let stated = if height {
        item.size().height
    } else {
        item.size().width
    };
    if !stated.is_auto() {
        return true;
    }
    let margin = item.margin();
    let (start, end) = if height {
        (margin.top, margin.bottom)
    } else {
        (margin.left, margin.right)
    };
    let stretches = |alignment: Option<raikiri_layout_style::values::AlignSelf>, fallback| {
        matches!(
            alignment.unwrap_or(fallback).keyword,
            AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch
        )
    };
    if oof {
        let inset = item.inset();
        let (alignment, inset_start, inset_end) = if height {
            (item.bridge_align_self(), inset.top, inset.bottom)
        } else {
            (item.bridge_justify_self(), inset.left, inset.right)
        };
        return !inset_start.is_auto()
            && !inset_end.is_auto()
            && stretches(alignment, raikiri_layout_style::values::AlignSelf::NORMAL);
    }
    parent.is_some_and(|parent| {
        let container = tree.physical_style(parent);
        if let Some(main_is_width) = main_is_width {
            return alignment_stretches(&container, &item, main_is_width);
        }
        let alignment = if height != vertical_parent {
            stretches(item.bridge_align_self(), container.align_items())
        } else {
            stretches(item.bridge_justify_self(), container.justify_items())
        };
        tree.nodes[parent].formatting_context == FormattingContext::Grid
            && alignment
            && !start.is_auto()
            && !end.is_auto()
    })
}

/// Lay out an out-of-flow box whose containing block is an inline element.
/// That placement path supplies definite inset sizes itself, so apply the
/// intrinsic bounds to those sizes before dispatching the child layout.
pub(crate) fn with_oof_child_content_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    mut inputs: LayoutInput,
    dispatch: impl FnOnce(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let idx = usize::from(node_id);
    let limits = tree.nodes[idx].content_limits();
    if limits == ContentLimits::NONE || !is_oof_box(tree, idx) || is_table_content_limits(tree, idx)
    {
        return dispatch(tree, node_id, inputs);
    }

    if tree.context.content_limit_probes.contains(&idx) {
        // The outer OOF wrapper has already installed numeric bounds. Avoid
        // measuring keywords again, but constrain inline-CB known dimensions
        // even when a fresh cache miss dispatches this final placement.
        if let Some(known) = inputs.known_dimensions.width {
            let known = clamp_known_width_to_style(tree, idx, inputs.parent_size.width, known);
            inputs.known_dimensions.width = Some(known);
            inputs.available_space.width = AvailableSpace::Definite(known);
        }
        inputs.known_dimensions.height = inputs.known_dimensions.height.map(|known| {
            clamp_known_height_to_style(
                tree,
                idx,
                inputs.parent_size.height,
                inputs.parent_size.width,
                known,
            )
        });
        return dispatch(tree, node_id, inputs);
    }

    scoped(tree, |tree| {
        let cache = tree.take_layout_cache(idx);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let width =
                if limits.has_width() || (is_replaced_content(tree, idx) && limits.has_height()) {
                    resolved_width_bounds(tree, node_id, &limits, &inputs)
                } else {
                    Bounds::default()
                };
            let adjustment =
                box_sizing_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
            with_size_overrides(tree, idx, width.overrides(true, adjustment), |tree| {
                if let Some(known) = inputs.known_dimensions.width {
                    let known = clamp_known_width_to_style(
                        tree,
                        idx,
                        inputs.parent_size.width,
                        width.apply(known),
                    );
                    inputs.known_dimensions.width = Some(known);
                    inputs.available_space.width = AvailableSpace::Definite(known);
                }
                let height = if limits.has_height() {
                    resolved_height_bounds(tree, node_id, &limits, &inputs, width)
                } else {
                    Bounds::default()
                };
                let adjustment = box_sizing_height_adjustment(
                    tree,
                    idx,
                    inputs.parent_size.width.unwrap_or(0.0),
                );
                with_size_overrides(tree, idx, height.overrides(false, adjustment), |tree| {
                    if limits.has_height() {
                        inputs.known_dimensions.height =
                            inputs.known_dimensions.height.map(|known| {
                                clamp_known_height_to_style(
                                    tree,
                                    idx,
                                    inputs.parent_size.height,
                                    inputs.parent_size.width,
                                    height.apply(known),
                                )
                            });
                    }
                    dispatch(tree, node_id, inputs)
                })
            })
        }));
        tree.restore_layout_cache(idx, cache);
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

/// Resolve intrinsic limits before Taffy's out-of-flow algorithm reads a
/// candidate's style. The preliminary pass supplies the exact available
/// inset room, including static-position and grid-area adjustments; a second
/// pass with numeric min/max constraints removed supplies that unconstrained
/// room when those numeric constraints would have clamped it.
pub(crate) fn with_oof_content_limits<R>(
    tree: &mut LayoutSession<'_>,
    candidate_ids: Option<&[NodeId]>,
    clear_cached_nodes: &[NodeId],
    mut dispatch: impl FnMut(&mut LayoutSession<'_>) -> R,
) -> R {
    if candidate_ids.is_some() && tree.context.oof_content_limit_prepass_depth > 0 {
        return dispatch(tree);
    }
    let targets = candidate_ids
        .map(|candidates| {
            candidates
                .iter()
                .map(|&candidate| usize::from(candidate))
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| {
            (0..tree.nodes.len())
                .filter(|&idx| is_oof_box(tree, idx))
                .collect()
        })
        .into_iter()
        .filter(|&idx| {
            tree.nodes[idx].content_limits() != ContentLimits::NONE
                && is_oof_box(tree, idx)
                && !is_table_content_limits(tree, idx)
        })
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return dispatch(tree);
    }

    scoped(tree, |tree| {
        let saved_caches = targets
            .iter()
            .map(|&idx| (idx, tree.take_layout_cache(idx)))
            .collect::<Vec<_>>();

        let suppress_nested_prepasses = candidate_ids.is_some();
        let saved_prepass_caches = suppress_nested_prepasses.then(|| {
            (0..tree.nodes.len())
                .map(|idx| tree.clone_layout_cache(idx))
                .collect::<Vec<_>>()
        });
        let mut saved_prepass_caches = saved_prepass_caches;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tree.with_overrides(Vec::new(), |tree| {
                let constrained_inputs =
                    capture_oof_layout_inputs(tree, &mut dispatch, suppress_nested_prepasses);
                let raw_targets = targets
                    .iter()
                    .copied()
                    .filter(|idx| constrained_inputs.contains_key(idx))
                    .filter(|&idx| {
                        let style = tree.physical_style(idx);
                        let (min, max) = (style.min_size(), style.max_size());
                        !min.width.is_auto()
                            || !min.height.is_auto()
                            || !max.width.is_auto()
                            || !max.height.is_auto()
                    })
                    .collect::<Vec<_>>();
                let raw_inputs = if raw_targets.is_empty() {
                    None
                } else {
                    use LengthProperty::*;
                    let entries = raw_targets
                        .iter()
                        .flat_map(|&idx| {
                            let key = tree.nodes.box_key(idx).expect("live OOF candidate");
                            neutral_size_overrides(&[MinWidth, MinHeight, MaxWidth, MaxHeight])
                                .into_iter()
                                .map(move |entry| (key, entry))
                        })
                        .collect();
                    Some(tree.with_overrides(entries, |tree| {
                        capture_oof_layout_inputs(tree, &mut dispatch, suppress_nested_prepasses)
                    }))
                };

                for &idx in &targets {
                    let Some(positioned_inputs) = constrained_inputs.get(&idx) else {
                        continue;
                    };
                    let limits = tree.nodes[idx].content_limits();
                    let node_id = NodeId::from(idx);
                    let width = if limits.has_width()
                        || (is_replaced_content(tree, idx) && limits.has_height())
                    {
                        let inputs = raw_inputs
                            .as_ref()
                            .and_then(|inputs| inputs.get(&idx))
                            .unwrap_or(positioned_inputs);
                        resolved_width_bounds(tree, node_id, &limits, inputs)
                    } else {
                        Bounds::default()
                    };
                    let width_adjustment = box_sizing_adjustment(
                        tree,
                        idx,
                        positioned_inputs.parent_size.width.unwrap_or(0.0),
                    );
                    push_size_overrides(tree, idx, width.overrides(true, width_adjustment));

                    if limits.has_height() {
                        let mut height_inputs = *positioned_inputs;
                        if limits.has_width()
                            && let Some(known) = height_inputs.known_dimensions.width
                        {
                            let known = clamp_known_width_to_style(
                                tree,
                                idx,
                                height_inputs.parent_size.width,
                                known,
                            );
                            height_inputs.known_dimensions.width = Some(known);
                            height_inputs.available_space.width = AvailableSpace::Definite(known);
                        }
                        let height =
                            resolved_height_bounds(tree, node_id, &limits, &height_inputs, width);
                        let height_adjustment = box_sizing_height_adjustment(
                            tree,
                            idx,
                            positioned_inputs.parent_size.width.unwrap_or(0.0),
                        );
                        push_size_overrides(tree, idx, height.overrides(false, height_adjustment));
                    }
                }

                if let Some(caches) = saved_prepass_caches.take() {
                    // Discard cache entries produced while descendant OOF wrappers
                    // were bypassed for this candidate's preliminary measurements.
                    debug_assert_eq!(caches.len(), tree.nodes.len());
                    for (idx, cache) in caches.into_iter().enumerate() {
                        tree.restore_layout_cache(idx, cache);
                    }
                }
                for &node_id in clear_cached_nodes {
                    tree.nodes[usize::from(node_id)].cache.clear();
                }
                for &idx in &targets {
                    tree.nodes[idx].cache = LayoutCache::new();
                    tree.context.content_limit_probes.push(idx);
                }
                let output = dispatch(tree);
                for _ in &targets {
                    tree.context.content_limit_probes.pop();
                }
                output
            })
        }));
        if let Some(caches) = saved_prepass_caches {
            for (idx, cache) in caches.into_iter().enumerate() {
                tree.restore_layout_cache(idx, cache);
            }
        }
        for (idx, cache) in saved_caches.into_iter().rev() {
            tree.restore_layout_cache(idx, cache);
        }
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

/// Used percentage padding for the boxes positioned against a physical
/// containing area, and intrinsic width floors for the tables among them.
/// Padding refers to the inline size of the area; width constraints continue
/// to refer to its physical width.
pub(super) fn table_size_overrides(
    tree: &mut LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
    vertical: bool,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let mut overrides = Vec::new();
    if vertical {
        overrides.extend(inline_size_padding_overrides(
            tree,
            candidates,
            containing_size.height,
        ));
    }
    let floors = tree.with_overrides(overrides.clone(), |tree| {
        table_width_floors(tree, candidates, containing_size)
    });
    overrides.extend(floors);
    overrides
}

/// The percentage padding of the `candidates`, positioned against a vertical
/// containing block, resolved against `inline_size`, the inline size of that
/// block (CSS Writing Modes 4 §7.1): its physical height.
///
/// Taffy resolves the padding of a box against the physical width of the
/// containing block. That is the inline size for a box that lays out on
/// vertical axes, which the library transposes, but not for a table or a box
/// that flows horizontally.
fn inline_size_padding_overrides(
    tree: &mut LayoutSession<'_>,
    candidates: &[NodeId],
    inline_size: f32,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let mut overrides = Vec::new();
    for &candidate in candidates {
        let idx = usize::from(candidate);
        if !is_table_content_limits(tree, idx) && tree.has_vertical_writing_mode(idx) {
            continue;
        }
        let padding = tree.physical_style(idx).padding();
        let key = tree.nodes.box_key(idx).expect("live out-of-flow box");
        for (property, edge) in [
            (LengthProperty::PaddingTop, padding.top),
            (LengthProperty::PaddingRight, padding.right),
            (LengthProperty::PaddingBottom, padding.bottom),
            (LengthProperty::PaddingLeft, padding.left),
        ] {
            if super::edge_depends_on_basis(edge) {
                let used = edge.resolve_or_zero(Some(inline_size));
                let entry = OwnedPropertyOverride::length(
                    property,
                    raikiri_style::ComputedLengthPercentageOrAuto::Px(used),
                    true,
                )
                .expect("resolved pixel padding");
                overrides.push((key, entry));
            }
        }
    }
    overrides
}

/// Width bounds that preserve the intrinsic width of positioned tables.
/// Horizontal tables whose used padding differs also need a minimum before
/// the parent fixes an authored width; their intrinsic border box is kept
/// while final column layout subtracts the used edges.
///
/// A table is never narrower than its columns can be, whatever its `max-width`
/// says (CSS Tables 3 §3, csswg-drafts#5336), but the library clamps every
/// out-of-flow box to its `max-width`, so a table with a `max-width` below its
/// min-content width came out as wide as the limit. The table is measured at
/// its min-content width, without its own `width`, `min-width` and `max-width`,
/// and a `max-width` below that width is raised to it. A `max-width` the
/// content fits in stays as it is: the library also offers the table that room
/// to wrap its content in. Width percentages use the physical width of
/// `containing_size`; percentage padding has already been resolved by
/// [`table_size_overrides`].
fn table_width_floors(
    tree: &mut LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let containing_width = containing_size.width;
    let limited = candidates
        .iter()
        .copied()
        .filter_map(|candidate| {
            let idx = usize::from(candidate);
            if !is_table_content_limits(tree, idx) || ignores_content_for_width(tree, idx) {
                return None;
            }
            let style = tree.physical_style(idx);
            let minimum_floor = !tree.has_vertical_writing_mode(idx)
                && style.padding() != style.intrinsic_table_padding();
            let adjustment = box_sizing_adjustment(tree, idx, containing_width);
            let maximum = style
                .max_size()
                .width
                .maybe_resolve(Some(containing_width))
                .map(|maximum| maximum + adjustment);
            if maximum.is_none() && !minimum_floor {
                return None;
            }
            Some((candidate, maximum, adjustment, minimum_floor))
        })
        .collect::<Vec<_>>();
    if limited.is_empty() {
        return Vec::new();
    }
    scoped(tree, |tree| {
        limited
            .into_iter()
            .flat_map(|(node_id, maximum, adjustment, minimum_floor)| {
                let idx = usize::from(node_id);
                let minimum =
                    min_content_width_without_limits(tree, node_id, containing_width, Vec::new());
                use LengthProperty::*;
                let key = tree.nodes.box_key(idx).expect("live out-of-flow table");
                let mut floors = Vec::new();
                if minimum_floor {
                    let authored_minimum = tree
                        .physical_style(idx)
                        .min_size()
                        .width
                        .maybe_resolve(Some(containing_width))
                        .unwrap_or(0.0)
                        + adjustment;
                    if minimum > authored_minimum {
                        floors.push((
                            key,
                            OwnedPropertyOverride::length(
                                MinWidth,
                                raikiri_style::ComputedLengthPercentageOrAuto::Px(
                                    (minimum - adjustment).max(0.0),
                                ),
                                true,
                            )
                            .expect("resolved pixel bound"),
                        ));
                    }
                }
                if maximum.is_some_and(|maximum| minimum > maximum) {
                    floors.push((
                        key,
                        OwnedPropertyOverride::length(
                            MaxWidth,
                            raikiri_style::ComputedLengthPercentageOrAuto::Px(
                                (minimum - adjustment).max(0.0),
                            ),
                            true,
                        )
                        .expect("resolved pixel bound"),
                    ));
                }
                floors
            })
            .collect()
    })
}

/// The min-content border-box width of the out-of-flow box `node_id`, measured
/// without its `width`, `min-width` and `max-width` and with the `extra`
/// overrides, as a box in a containing block `containing_width` wide.
fn min_content_width_without_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    containing_width: f32,
    extra: Vec<OwnedPropertyOverride>,
) -> f32 {
    let idx = usize::from(node_id);
    let along = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size {
            width: false,
            height: false,
        },
        parent_size: Size {
            width: Some(containing_width),
            height: None,
        },
        available_space: Size {
            width: AvailableSpace::MinContent,
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let key = MeasureKey::new(tree, idx, true, &along, Bounds::default(), None);
    use LengthProperty::*;
    let mut neutral = neutral_size_overrides(&[Width, MinWidth, MaxWidth]);
    neutral.extend(extra);
    probe(tree, node_id, key, along, neutral)
}

/// The padding and border of the box `idx` summed along each axis, whatever its
/// `box-sizing`: the smallest border box it can have.
fn padding_border_sum(tree: &LayoutSession<'_>, idx: usize, basis: Option<f32>) -> Size<f32> {
    let style = tree.physical_style(idx);
    (style.padding().resolve_or_zero(basis) + style.border().resolve_or_zero(basis)).sum_axes()
}

/// Lay out a vertical flex or grid container with any authored ratio source
/// size raised to its padding and border before its axes are transposed.
/// Parent-imposed dimensions and intrinsic content measurements stay intact.
pub(super) fn with_vertical_ratio_stated_size_clamp(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    layout: impl FnOnce(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let idx = usize::from(node_id);
    if !tree.has_vertical_writing_mode(idx)
        || inputs.sizing_mode != SizingMode::InherentSize
        || tree.nodes[idx].ratio_in_content_box
    {
        return layout(tree, node_id, inputs);
    }
    let padding_basis = super::vertical_block::containing_inline_size(tree, idx, &inputs);
    let Some(clamp) = ratio_stated_size_clamp(tree, idx, inputs.parent_size, padding_basis) else {
        return layout(tree, node_id, inputs);
    };
    with_saved_probe_caches(tree, 1, |tree, saved| {
        saved.push((idx, tree.take_layout_cache(idx)));
        tree.push_local_overrides(vec![clamp]);
        layout(tree, node_id, inputs)
    })
}

/// The border-box sizes of the `candidates`, out-of-flow boxes or items of a
/// grid, with an aspect ratio that are smaller than the padding and border they
/// hold, raised to them.
///
/// A border box is no smaller than its padding and border, and the ratio
/// relates the box that results. The library derives the size the box does not
/// state from the one it states before it raises that to the padding and
/// border, so `aspect-ratio: 2 / 1; height: 40px` with 25px of border would be
/// 80px wide, not 100px as the 50px-tall box is.
pub(super) fn ratio_stated_size_clamps(
    tree: &LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    candidates
        .iter()
        .filter_map(|&candidate| {
            ratio_stated_size_clamp(
                tree,
                usize::from(candidate),
                containing_size.map(Some),
                Some(containing_size.width),
            )
        })
        .collect()
}

/// One authored physical ratio source below its edge floor, resolved with
/// independent physical size and containing-inline padding bases.
fn ratio_stated_size_clamp(
    tree: &LayoutSession<'_>,
    idx: usize,
    size_basis: Size<Option<f32>>,
    padding_basis: Option<f32>,
) -> Option<(BoxKey, OwnedPropertyOverride)> {
    let style = tree.physical_style(idx);
    if style.stated_aspect_ratio().is_none() || style.box_sizing() == BoxSizing::ContentBox {
        return None;
    }
    let edges = padding_border_sum(tree, idx, padding_basis);
    let size = style.size();
    // The ratio derives a size only from the one the box states in the
    // other axis, so a box that states both has nothing to relate.
    for (property, stated, other, floor, basis) in [
        (
            LengthProperty::Width,
            size.width,
            size.height,
            edges.width,
            size_basis.width,
        ),
        (
            LengthProperty::Height,
            size.height,
            size.width,
            edges.height,
            size_basis.height,
        ),
    ] {
        // Intrinsic widths of an out-of-flow box still follow its stated
        // height through the ratio. A fixed width does not.
        let intrinsic_oof_width = property == LengthProperty::Height
            && is_oof_box(tree, idx)
            && matches!(
                other.expand(),
                ExpandedDimension::MinContent | ExpandedDimension::MaxContent
            );
        if (other.is_auto() || intrinsic_oof_width)
            && stated
                .maybe_resolve(basis)
                .is_some_and(|stated| stated < floor)
        {
            let entry = OwnedPropertyOverride::length(
                property,
                raikiri_style::ComputedLengthPercentageOrAuto::Px(floor),
                true,
            )
            .expect("resolved pixel size");
            let key = tree.nodes.box_key(idx).expect("live aspect-ratio box");
            return Some((key, entry));
        }
    }
    None
}

/// Whether the box `idx` has a preferred aspect ratio of its own and a layout
/// that [`ratio_stated_size_clamps`] and [`ratio_width_floors`] can reason
/// about: not a table, not replaced, not in a vertical writing mode, and with
/// no limits on its content.
fn is_plain_ratio_box(tree: &LayoutSession<'_>, idx: usize) -> bool {
    tree.nodes[idx].content_limits() == ContentLimits::NONE
        && !is_table_content_limits(tree, idx)
        && !is_replaced_content(tree, idx)
        && !tree.has_vertical_writing_mode(idx)
        && tree.physical_style(idx).stated_aspect_ratio().is_some()
}

/// Whether the insets of the out-of-flow box `idx` with an aspect ratio and
/// an `auto` height give it a height its width depends on through the ratio,
/// as a `height` the box states would: its `top` and `bottom` are both set
/// and it aligns to `normal` or `stretch` along the vertical axis. With
/// `left` and `right` both set too and a `normal` or `stretch` horizontal
/// alignment, a `normal` vertical alignment leaves the width the axis they
/// stretch instead, and only an explicit `stretch` keeps the height.
///
/// Chromium sizes `position: absolute; top: 0; bottom: 0; width: 80px;
/// aspect-ratio: 1` around content 150px wide at 150px by 150px, and keeps it
/// at 80px by 80px with `align-self: center` or with `left: 0; right: 0`.
fn oof_height_from_insets(tree: &LayoutSession<'_>, idx: usize) -> Option<InsetHeight> {
    use raikiri_layout_style::values::{AlignItemsKeyword, AlignSelf};
    if !is_oof_box(tree, idx)
        || tree.oof_in_vertical_container(idx)
        || tree.transposed_child_view(idx).is_some()
    {
        return None;
    }
    let style = tree.physical_style(idx);
    // `auto` aligns an out-of-flow box as `normal`.
    let keyword = |alignment: Option<AlignSelf>| {
        alignment.map_or(AlignItemsKeyword::Normal, |alignment| alignment.keyword)
    };
    let stretches = |keyword| {
        matches!(
            keyword,
            AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch
        )
    };
    let (align, justify) = (
        keyword(style.bridge_align_self()),
        keyword(style.bridge_justify_self()),
    );
    let inset = style.inset();
    let width_stretched = !inset.left.is_auto() && !inset.right.is_auto() && stretches(justify);
    let stretched = align == AlignItemsKeyword::Stretch;
    (style.size().height.is_auto()
        && !inset.top.is_auto()
        && !inset.bottom.is_auto()
        && stretches(align)
        && (stretched || !width_stretched))
        .then_some(InsetHeight { stretched })
}

/// A height the insets of an out-of-flow box give it (see
/// [`oof_height_from_insets`]).
#[derive(Clone, Copy)]
struct InsetHeight {
    /// Whether the box aligns to an explicit `stretch` along the vertical
    /// axis, which keeps the height the insets give it whatever the ratio
    /// makes of its width.
    stretched: bool,
}

/// Whether the box `idx` with an aspect ratio takes the content floor of
/// [`ratio_width_floors`] as its minimum width: its `min-width` is `auto` and
/// it is not a scroll container. An out-of-flow box that clips its overflow
/// takes none either: Chromium keeps `position: absolute; top: 0; bottom: 0;
/// width: 80px; aspect-ratio: 1; overflow: clip` at 80px by 80px around
/// content 150px wide.
fn takes_content_width_floor(tree: &LayoutSession<'_>, idx: usize) -> bool {
    let style = tree.physical_style(idx);
    let overflow = style.overflow().x;
    style.min_size().width.is_auto()
        && !overflow.is_scroll_container()
        && !(is_oof_box(tree, idx) && overflow == raikiri_layout_style::values::Overflow::Clip)
}

/// The min-content width of the box `node_id` in a containing block
/// `containing_width` wide, measured without its sizes, their bounds and its
/// aspect ratio: the automatic minimum width of a box whose width its ratio
/// depends on.
fn ratio_content_min_width(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    containing_width: f32,
) -> f32 {
    // Intrinsic width is measured without height constraints: a wrapping
    // column breaks at the room it is offered.
    let mut unlimited = vec![OwnedPropertyOverride::aspect_ratio(None)];
    unlimited.extend(neutral_size_overrides(&[
        LengthProperty::Height,
        LengthProperty::MinHeight,
        LengthProperty::MaxHeight,
    ]));
    min_content_width_without_limits(tree, node_id, containing_width, unlimited)
}

/// The automatic minimum width of the `candidates`, out-of-flow boxes or items
/// of a grid, with an aspect ratio and a height they state, or that their
/// insets give them (see [`oof_height_from_insets`]): their min-content
/// width, which the content raises that width to unless the box scrolls or
/// states a `min-width` (CSS Sizing 4 §5.1). The `max-width` of the box caps
/// it.
///
/// The library takes the width the ratio gives for such a box as final, so a
/// box whose content needs more room is narrower than its content. It clamps
/// that width to the `min-width` of the box, so the floor goes there. A
/// minimum width carries across the ratio into a minimum height, which a box
/// that states its height must not get. An automatic minimum height is set
/// to `0`, even when an authored minimum width opts out of the content floor.
/// An authored minimum height remains intact, including the legitimate width
/// minimum it transfers through the ratio.
///
/// Chromium also applies this content floor to intrinsic and definite widths
/// of genuinely out-of-flow boxes. A definite width keeps its preferred size;
/// only its content minimum can raise it, not the width the ratio would give.
///
/// The width is measured without the `width`, `min-width`, `max-width` and
/// aspect ratio of the box, at its min-content size. A box that relates its
/// border boxes is also no narrower than the width its ratio gives the padding
/// and border it holds, since it is no shorter than them: the library takes the
/// width from the height the box states before it raises that height. A box
/// that states its width keeps it, unless its insets give it its height: the
/// library takes the height the ratio gives the width it states before it
/// raises that width, so the raised width goes in as the width it states. A
/// `min-width` larger than the `max-width` stays what the box asked for.
pub(super) fn ratio_width_floors(
    tree: &mut LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let containing_width = containing_size.width;
    let following = candidates
        .iter()
        .copied()
        .filter(|&candidate| {
            let idx = usize::from(candidate);
            if !is_plain_ratio_box(tree, idx) {
                return false;
            }
            let style = tree.physical_style(idx);
            let width = style.size().width;
            let oof_width = is_oof_box(tree, idx)
                && (matches!(
                    width.expand(),
                    ExpandedDimension::MinContent | ExpandedDimension::MaxContent
                ) || width.maybe_resolve(Some(containing_size.width)).is_some());
            (width.is_auto() || oof_width)
                && (style
                    .size()
                    .height
                    .maybe_resolve(Some(containing_size.height))
                    .is_some()
                    || oof_height_from_insets(tree, idx).is_some())
        })
        .collect::<Vec<_>>();
    if following.is_empty() {
        return Vec::new();
    }
    scoped(tree, |tree| {
        following
            .into_iter()
            .flat_map(|node_id| {
                let idx = usize::from(node_id);
                let style = tree.physical_style(idx);
                let content_minimum = takes_content_width_floor(tree, idx);
                let inset_height = oof_height_from_insets(tree, idx);
                let contained = super::contained_ratio_item(tree, idx);
                let automatic_height = style.min_size().height.is_auto();
                // A box whose insets give it its height takes the width its
                // minimum raises it to as the one it states, from which the
                // ratio gives the height. An explicit `stretch` stretches the
                // height to the insets whatever the width, so the ratio has
                // nothing to give.
                let stated_width = style
                    .size()
                    .width
                    .maybe_resolve(Some(containing_width))
                    .filter(|_| inset_height.is_some());
                let stretched = inset_height.is_some_and(|height| height.stretched);
                let max_height = style
                    .max_size()
                    .height
                    .maybe_resolve(Some(containing_size.height));
                let mut floors = Vec::with_capacity(3);
                let box_style = super::block_flow::style_input::physical(tree, idx);
                let metrics = super::block_flow::Metrics::resolve(
                    &box_style,
                    false,
                    tree.nodes[idx].ratio_in_content_box,
                    LayoutInput {
                        parent_size: containing_size.map(Some),
                        ..LayoutInput::HIDDEN
                    },
                );
                // A box is no shorter than its padding and border, so it is no
                // narrower than the width the ratio gives that height, whatever
                // the height it states. A width the box states is not the
                // ratio's to give, even a percentage the block flow keeps the
                // ratio for.
                let edge_height = (metrics.padding + metrics.border).vertical_axis_sum();
                let states_width = style
                    .size()
                    .width
                    .maybe_resolve(Some(containing_width))
                    .is_some();
                let edge_floor = match box_style.aspect_ratio {
                    Some(ratio)
                        if !states_width
                            && box_style.box_sizing != BoxSizing::ContentBox
                            && !tree.nodes[idx].ratio_in_content_box =>
                    {
                        edge_height * ratio
                    }
                    _ => 0.0,
                };
                let adjustment = box_sizing_adjustment(tree, idx, containing_width);
                let capped = |minimum: f32| {
                    metrics
                        .own_max
                        .width
                        .map_or(minimum, |max| minimum.min(max))
                };
                // The minimum width installed, which the library carries
                // across the ratio into a minimum height.
                let mut carried = None;
                if content_minimum {
                    let minimum = ratio_content_min_width(tree, node_id, containing_width);
                    // Installing a content floor must preserve a minimum
                    // legitimately transferred from an authored min-height.
                    let minimum = minimum
                        .max(metrics.min.width.unwrap_or(0.0))
                        .max(edge_floor);
                    let minimum = (capped(minimum) - adjustment).max(0.0);
                    floors.push((LengthProperty::MinWidth, minimum));
                    carried = Some(minimum);
                    if stated_width.is_some_and(|width| !stretched && minimum > width) {
                        floors.push((LengthProperty::Width, minimum));
                    }
                } else {
                    // A `min-width` or an overflow that opts out of the content
                    // floor leaves the box as narrow as it states. The floor the
                    // edges give never lowers the authored minimum, which wins
                    // over a smaller `max-width`.
                    let floor = capped(edge_floor);
                    if floor > metrics.min.width.unwrap_or(0.0) {
                        let floor = (floor - adjustment).max(0.0);
                        floors.push((LengthProperty::MinWidth, floor));
                        carried = Some(floor);
                    }
                }
                match inset_height {
                    // A height the box states, or the insets stretch it to,
                    // takes no minimum from the width.
                    None if automatic_height => floors.push((LengthProperty::MinHeight, 0.0)),
                    // A size-contained box relates its sizes through its ratio
                    // itself, with the height its contained size names as the
                    // floor of an `auto` minimum height.
                    Some(InsetHeight { stretched: true }) if automatic_height && !contained => {
                        floors.push((LengthProperty::MinHeight, 0.0));
                    }
                    // Otherwise the height follows the width, and the minimum
                    // the width carries over yields to the maximum height,
                    // which the out-of-flow view compares for lengths only.
                    Some(_) if automatic_height => {
                        if let (Some(cap), Some(carried), Some(ratio)) =
                            (max_height, carried, box_style.aspect_ratio)
                            && carried / ratio > cap
                        {
                            floors.push((LengthProperty::MinHeight, cap));
                        }
                    }
                    _ => {}
                }
                let key = tree.nodes.box_key(idx).expect("live box");
                let unrelated = (stretched && stated_width.is_some())
                    .then(|| (key, OwnedPropertyOverride::aspect_ratio(None)));
                floors
                    .into_iter()
                    .map(move |(property, size)| {
                        let entry = OwnedPropertyOverride::length(
                            property,
                            raikiri_style::ComputedLengthPercentageOrAuto::Px(size),
                            true,
                        )
                        .expect("resolved pixel bound");
                        (key, entry)
                    })
                    .chain(unrelated)
            })
            .collect()
    })
}

/// The length that stands for "no maximum" where a bound must be installed so
/// that the library does not carry one across the aspect ratio of a box.
const NO_MAXIMUM: f32 = 1.0e9;

/// The border-box height of the out-of-flow box `node_id` when it is laid out
/// `width` wide with no aspect ratio and an `auto` height: the height of its
/// content, as a box in a containing block `containing_width` wide.
fn height_without_ratio(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    containing_width: f32,
    width: f32,
) -> f32 {
    let idx = usize::from(node_id);
    let along = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: Some(width),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: false,
        },
        parent_size: Size {
            width: Some(containing_width),
            height: None,
        },
        available_space: Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let pinned = Bounds {
        min: Some(width),
        max: Some(width),
    };
    let key = MeasureKey::new(tree, idx, false, &along, pinned, None);
    use LengthProperty::*;
    let mut entries = vec![OwnedPropertyOverride::aspect_ratio(None)];
    entries.extend(neutral_size_overrides(&[Height, MinHeight, MaxHeight]));
    entries.extend(pinned.overrides(true, box_sizing_adjustment(tree, idx, containing_width)));
    probe(tree, node_id, key, along, entries)
}

/// The border-box minimum height that the `min-width` of the box `idx` carries
/// across its aspect ratio when its `min-height` is `auto`, or `0` where it
/// carries none.
fn min_height_from_min_width(
    tree: &LayoutSession<'_>,
    idx: usize,
    containing_size: Size<f32>,
) -> f32 {
    let mut style = super::block_flow::style_input::physical(tree, idx);
    style.min_size.height = LengthPercentageAuto::auto();
    super::block_flow::Metrics::resolve(
        &style,
        false,
        tree.nodes[idx].ratio_in_content_box,
        LayoutInput {
            parent_size: containing_size.map(Some),
            ..LayoutInput::HIDDEN
        },
    )
    .min
    .height
    .unwrap_or(0.0)
}

/// The maximum sizes of the box `idx`, a box with an aspect ratio in a
/// containing block of `containing_size`, that the library gets wrong when it
/// carries a maximum size across the ratio.
///
/// - A border-box maximum smaller than the padding and border of the box is
///   raised to them before it is carried: the box is no smaller than that, and
///   its other size follows from the box that results (`aspect-ratio: 2 / 1;
///   max-height: 40px` with 25px of border is 100px wide, not 80px).
///   `Metrics::resolve` does the same for a box in flow.
/// - A size the box states is not one the other axis carries a maximum into:
///   a maximum height does not move the width the box states, and the other way
///   round (CSS Sizing 4 §4.2). The library carries it whatever the box states,
///   so the maximum the box does not state itself is installed as the one that
///   does nothing.
fn ratio_max_size_overrides(
    tree: &LayoutSession<'_>,
    idx: usize,
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let key = tree.nodes.box_key(idx).expect("live aspect-ratio box");
    let style = tree.physical_style(idx);
    let (size, max) = (style.size(), style.max_size());
    let edges = padding_border_sum(tree, idx, Some(containing_size.width));
    let border_box = style.box_sizing() != BoxSizing::ContentBox;
    let stated = Size {
        width: size.width.maybe_resolve(Some(containing_size.width)),
        height: size.height.maybe_resolve(Some(containing_size.height)),
    };
    let own_max = Size {
        width: max.width.maybe_resolve(Some(containing_size.width)),
        height: max.height.maybe_resolve(Some(containing_size.height)),
    };
    // An `auto` height is no shorter than the content, which a `max-width`
    // carried across the ratio does not clamp (CSS Sizing 4 §5.1): the box
    // applies the height its ratio gives itself, raised by its content.
    // A box whose insets give it a size takes that size before the bound,
    // and keeps the one carried across.
    let inset = style.inset();
    // A size-contained box takes its height from the size its containment
    // names, and a grid item from its area.
    let content_height_floor = is_oof_box(tree, idx)
        && !tree.nodes[idx].size_containment.height
        && stated.width.is_none()
        && (inset.left.is_auto() || inset.right.is_auto())
        && (inset.top.is_auto() || inset.bottom.is_auto())
        && style.min_size().height.is_auto()
        && !style.overflow().y.is_scroll_container();
    [
        (
            LengthProperty::MaxWidth,
            own_max.width,
            edges.width,
            stated.width.is_some(),
            max.height,
        ),
        (
            LengthProperty::MaxHeight,
            own_max.height,
            edges.height,
            stated.height.is_some() || content_height_floor,
            max.width,
        ),
    ]
    .into_iter()
    .filter_map(
        |(property, maximum, edge, states, other_maximum)| match maximum {
            Some(maximum) if border_box && maximum < edge => Some((key, px_length(property, edge))),
            None if states && !other_maximum.is_auto() => {
                Some((key, px_length(property, NO_MAXIMUM)))
            }
            _ => None,
        },
    )
    .collect()
}

/// The minimum of each axis of the `candidates`, out-of-flow boxes with an
/// aspect ratio in a containing block of `containing_size`, where the minimum
/// the ratio carries over from the other axis exceeds the maximum the box
/// states on that axis and either bound is a percentage or a `calc()`.
///
/// The out-of-flow view caps a carried minimum at the box's own maximum
/// (CSS Sizing 4 §5.2), but it reads the style before the containing block is
/// known, so it compares lengths only. The containing block of an out-of-flow
/// box is definite, so both bounds resolve here to the pixels they come to in
/// layout, and the cap goes in as the minimum of the axis, as the view reports
/// it for lengths: `min-height: 50%` of a 300px containing block gives a
/// square box with `max-width: 50px` a minimum width of 50px. A box that
/// states either size is left alone, as is a table, whose sizes have their
/// own overrides.
pub(super) fn ratio_carried_minimum_caps(
    tree: &LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    let needs_containing_block = |value: LengthPercentageAuto| {
        matches!(
            value.expand(),
            ExpandedLengthPercentageAuto::Percent(_) | ExpandedLengthPercentageAuto::Calc(_)
        )
    };
    let mut entries = Vec::new();
    for &candidate in candidates {
        let idx = usize::from(candidate);
        if is_table_content_limits(tree, idx) {
            continue;
        }
        let style = tree.query_style(idx, ReadRole::Oof);
        let (size, min, max) = (style.size(), style.min_size(), style.max_size());
        let Some(ratio) = style.aspect_ratio() else {
            continue;
        };
        if !size.width.is_auto() || !size.height.is_auto() {
            continue;
        }
        let key = tree
            .nodes
            .box_key(idx)
            .expect("an out-of-flow candidate has a box key");
        // The width takes the minimum height times the ratio, and the height
        // the minimum width over it.
        let axes = [
            (
                LengthProperty::MinWidth,
                min.width,
                max.width.maybe_resolve(Some(containing_size.width)),
                min.height.maybe_resolve(Some(containing_size.height)),
                ratio,
                needs_containing_block(max.width) || needs_containing_block(min.height),
            ),
            (
                LengthProperty::MinHeight,
                min.height,
                max.height.maybe_resolve(Some(containing_size.height)),
                min.width.maybe_resolve(Some(containing_size.width)),
                ratio.recip(),
                needs_containing_block(max.height) || needs_containing_block(min.width),
            ),
        ];
        for (property, own_min, own_max, other_min, factor, resolves_here) in axes {
            if let (true, true, Some(cap), Some(other)) =
                (resolves_here, own_min.is_auto(), own_max, other_min)
                && other * factor > cap
            {
                entries.push((key, px_length(property, cap)));
            }
        }
    }
    entries
}

/// The sizes of the `candidates`, out-of-flow boxes with an aspect ratio in a
/// containing block of `containing_size`, that the library gets wrong when it
/// carries a bound across the ratio or takes the height the ratio gives for
/// final.
///
/// - The maximum sizes of [`ratio_max_size_overrides`].
/// - A box that states its width and leaves its height `auto` is no shorter
///   than its content at that width, unless it scrolls or states a `min-height`
///   (CSS Sizing 4 §5.1). The library takes the height the ratio gives as final,
///   so the floor goes in as the `min-height` of the box, bounded by its
///   `max-height`. That `min-height` replaces the one the box's `min-width`
///   carries across the ratio, so it holds that one too, and so does a
///   `min-height` the box states where the carried one is larger.
///
/// The mirror of [`ratio_width_floors`], which does the same for a box that
/// states its height.
pub(super) fn ratio_bound_overrides(
    tree: &mut LayoutSession<'_>,
    candidates: &[NodeId],
    containing_size: Size<f32>,
) -> Vec<(BoxKey, OwnedPropertyOverride)> {
    use raikiri_layout_style::values::AlignItemsKeyword;
    /// A height that the content raises to, still to be measured.
    struct HeightFloor {
        key: BoxKey,
        node_id: NodeId,
        width: f32,
        /// The ratio gives the height at `width`, which the floor raises and
        /// which also goes in as the maximum height: the library gives the
        /// box the height of the width before its bounds held it.
        ratio_height: Option<RatioHeight>,
        /// The min-content width raises `width`, up to its maximum.
        content_width_floor: Option<ContentWidthFloor>,
        adjustment: f32,
        transferred: f32,
        own_max: Option<f32>,
    }
    /// The ratio of a box and the box it relates.
    struct RatioHeight {
        ratio: f32,
        edges: Size<f32>,
        content_box: bool,
    }
    impl RatioHeight {
        /// The border-box height the ratio gives the border-box `width`.
        fn at(&self, width: f32) -> f32 {
            if self.content_box {
                (width - self.edges.width).max(0.0) / self.ratio + self.edges.height
            } else {
                (width / self.ratio).max(self.edges.height)
            }
        }
    }
    /// The border-box `max-height` the box states, no less than its padding
    /// and border.
    fn own_max_height_of(max: Option<f32>, adjustment: f32, edges: f32) -> Option<f32> {
        max.map(|size| (size + adjustment).max(edges))
    }
    /// The maximum border-box width up to which the min-content width raises
    /// the width of a box whose insets give it its height.
    struct ContentWidthFloor {
        max: Option<f32>,
    }
    let mut entries = Vec::new();
    let mut floors = Vec::new();
    for &candidate in candidates {
        let idx = usize::from(candidate);
        if !is_plain_ratio_box(tree, idx) {
            continue;
        }
        let key = tree.nodes.box_key(idx).expect("live aspect-ratio box");
        let style = tree.physical_style(idx);
        let (size, min, max) = (style.size(), style.min_size(), style.max_size());
        let edges = padding_border_sum(tree, idx, Some(containing_size.width));
        let border_box = style.box_sizing() != BoxSizing::ContentBox;
        let scrolls = style.overflow().y.is_scroll_container();
        let stated = Size {
            width: size.width.maybe_resolve(Some(containing_size.width)),
            height: size.height.maybe_resolve(Some(containing_size.height)),
        };
        let own_max = Size {
            width: max.width.maybe_resolve(Some(containing_size.width)),
            height: max.height.maybe_resolve(Some(containing_size.height)),
        };
        entries.extend(ratio_max_size_overrides(tree, idx, containing_size));
        let adjustment = if border_box {
            Size::ZERO
        } else {
            Size {
                width: edges.width,
                height: edges.height,
            }
        };
        let width_bounds = Bounds {
            min: Some(
                min.width
                    .maybe_resolve(Some(containing_size.width))
                    .map_or(0.0, |size| size + adjustment.width)
                    .max(edges.width),
            ),
            max: own_max.width.map(|size| size + adjustment.width),
        };
        // A box sized by its content whose left and right insets give it its
        // width keeps the `max-height` the library carries over from its
        // `max-width` (see `ratio_max_size_overrides`), and the library takes
        // the height the ratio gives the width before that width is held to
        // its bounds. The height of the content at the width the box gets
        // goes in as its `min-height`, and the height the ratio gives that
        // width, so raised, as its `max-height`. A box whose top and bottom
        // insets give it its height is left to `ratio_width_floors`.
        let inset = style.inset();
        let justify = style
            .bridge_justify_self()
            .map_or(AlignItemsKeyword::Normal, |alignment| alignment.keyword);
        if stated.width.is_none()
            && stated.height.is_none()
            && min.height.is_auto()
            && !scrolls
            // A percentage `max-width` is left to the library, which keeps the
            // width it gives within that maximum only without this floor.
            && matches!(
                max.width.expand(),
                raikiri_layout_style::values::ExpandedLengthPercentageAuto::Length(_)
            )
            && !tree.nodes[idx].display().is_flex_container()
            && !tree.nodes[idx].size_containment.height
            && (inset.top.is_auto() || inset.bottom.is_auto())
            && matches!(
                justify,
                AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch
            )
            && let Some(ratio) = style.stated_aspect_ratio().filter(|ratio| *ratio > 0.0)
        {
            let margin = style.margin();
            let resolve = |value: raikiri_layout_style::values::LengthPercentageAuto| {
                value.maybe_resolve(Some(containing_size.width))
            };
            if let (Some(left), Some(right)) = (resolve(inset.left), resolve(inset.right)) {
                let room = containing_size.width
                    - left
                    - right
                    - resolve(margin.left).unwrap_or(0.0)
                    - resolve(margin.right).unwrap_or(0.0);
                let transferred = if min.width.is_auto() {
                    0.0
                } else {
                    min_height_from_min_width(tree, idx, containing_size)
                };
                floors.push(HeightFloor {
                    key,
                    node_id: candidate,
                    width: width_bounds.apply(room.max(0.0)),
                    ratio_height: Some(RatioHeight {
                        ratio,
                        edges,
                        content_box: !border_box || tree.nodes[idx].ratio_in_content_box,
                    }),
                    content_width_floor: None,
                    adjustment: adjustment.height,
                    transferred,
                    own_max: own_max_height_of(own_max.height, adjustment.height, edges.height),
                });
            }
            continue;
        }
        let Some(stated_width) = stated.width.filter(|_| stated.height.is_none()) else {
            continue;
        };
        // The box that states its width takes no minimum width from the
        // minimum height it carries across the ratio, nor from the floor
        // installed below: its own `min-width` is the only one.
        let carries_minimum = !min.height.is_auto() || !scrolls;
        // A box whose insets give it its height takes the automatic minimum
        // width of `ratio_width_floors` instead, and its content height at
        // the width that minimum raises it to.
        let content_width_floor =
            oof_height_from_insets(tree, idx).is_some() && takes_content_width_floor(tree, idx);
        if min.width.is_auto() && carries_minimum && !content_width_floor {
            entries.push((key, px_length(LengthProperty::MinWidth, 0.0)));
        }
        let transferred = if min.width.is_auto() {
            0.0
        } else {
            min_height_from_min_width(tree, idx, containing_size)
        };
        let own_max_height = own_max_height_of(own_max.height, adjustment.height, edges.height);
        if !min.height.is_auto() {
            // The ratio gives the height of the width the minimum raised, even
            // where the box states a `min-height` of its own, which the library
            // then takes for the only minimum.
            let own_min = min
                .height
                .maybe_resolve(Some(containing_size.height))
                .map_or(0.0, |size| size + adjustment.height)
                .max(edges.height);
            let transferred =
                own_max_height.map_or(transferred, |maximum| transferred.min(maximum));
            if transferred > own_min {
                entries.push((
                    key,
                    px_length(
                        LengthProperty::MinHeight,
                        (transferred - adjustment.height).max(0.0),
                    ),
                ));
            }
            continue;
        }
        if scrolls {
            continue;
        }
        let width = width_bounds.apply(stated_width + adjustment.width);
        let content_width_floor = content_width_floor.then(|| ContentWidthFloor {
            max: own_max.width.map(|size| size + adjustment.width),
        });
        floors.push(HeightFloor {
            key,
            node_id: candidate,
            width,
            ratio_height: None,
            content_width_floor,
            adjustment: adjustment.height,
            transferred,
            own_max: own_max_height,
        });
    }
    if floors.is_empty() {
        return entries;
    }
    scoped(tree, |tree| {
        for floor in floors {
            let width = floor.content_width_floor.map_or(floor.width, |raise| {
                let minimum = ratio_content_min_width(tree, floor.node_id, containing_size.width);
                floor
                    .width
                    .max(raise.max.map_or(minimum, |max| minimum.min(max)))
            });
            let content = height_without_ratio(tree, floor.node_id, containing_size.width, width);
            // The floor installed as the `min-height` replaces the minimum
            // that the `min-width` carries across the ratio, so it holds that
            // one too.
            let height = content.max(floor.transferred);
            let height = floor.own_max.map_or(height, |maximum| height.min(maximum));
            entries.push((
                floor.key,
                px_length(
                    LengthProperty::MinHeight,
                    (height - floor.adjustment).max(0.0),
                ),
            ));
            if let Some(ratio) = floor.ratio_height {
                let height = ratio.at(width).max(height);
                let height = floor.own_max.map_or(height, |maximum| height.min(maximum));
                entries.push((
                    floor.key,
                    px_length(
                        LengthProperty::MaxHeight,
                        (height - floor.adjustment).max(0.0),
                    ),
                ));
            }
        }
    });
    entries
}

/// What the size of the containing block changes in the box `idx`: the `height`
/// it states, and the other sizes, minimum and maximum sizes and edges.
///
/// The sizes are resolved against a small, a medium and a large basis, so that
/// a `calc()` or `min()` that clamps at one of them still tells.
#[derive(Clone, Copy)]
struct ContainingBlockDependence {
    height: bool,
    others: bool,
}

fn containing_block_dependence(tree: &LayoutSession<'_>, idx: usize) -> ContainingBlockDependence {
    let sample = |basis: f32| {
        let style = tree.physical_style(idx);
        let basis = Some(basis);
        let (size, min, max) = (style.size(), style.min_size(), style.max_size());
        let edges = style.padding().resolve_or_zero(basis) + style.border().resolve_or_zero(basis);
        (
            size.height.maybe_resolve(basis),
            [
                size.width.maybe_resolve(basis),
                min.width.maybe_resolve(basis),
                min.height.maybe_resolve(basis),
                max.width.maybe_resolve(basis),
                max.height.maybe_resolve(basis),
                Some(edges.left),
                Some(edges.right),
                Some(edges.top),
                Some(edges.bottom),
            ],
        )
    };
    let first = sample(0.0);
    let others = [1.0e3, 1.0e6].map(sample);
    ContainingBlockDependence {
        height: others.iter().any(|other| other.0 != first.0),
        others: others.iter().any(|other| other.1 != first.1),
    }
}

/// The in-flow items of the grid `node_id` that take their width from a height
/// they state through their aspect ratio, and the overrides of those, as
/// [`ratio_stated_size_clamps`] and [`ratio_width_floors`] give them for an
/// out-of-flow box.
///
/// The grid algorithm sizes such an item from its stated size and ratio before
/// the content has a say, as it does for an out-of-flow box. An item whose sizes
/// depend on the grid area keeps its authored sizes: the area is not known until
/// the tracks are. An item whose only such size is a `height` as a percentage
/// of the area gets no minimum width here: it measures itself, so its automatic minimum is its min-content contribution,
/// which the algorithm asks for again once the rows are sized. Chromium makes
/// `aspect-ratio: 2/1; height: 50%` with 25px borders 137.5px wide in a 75px
/// row of a 100px grid: the column grows to the 125px the height of that row
/// gives, where a minimum taken at a zero height would hold it at the 50px of
/// the borders.
///
/// The overrides are written for a width along the columns, so the caller does
/// not ask for them for a grid that runs its algorithm on the axes of its own
/// writing mode.
fn grid_item_ratio_overrides(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
) -> (Vec<usize>, Vec<(BoxKey, OwnedPropertyOverride)>) {
    // The items, with whether the `height` they state depends on the area.
    let candidates = tree
        .child_ids(node_id)
        .filter_map(|child| {
            let idx = usize::from(child);
            if tree.nodes[idx].layout_display() == Display::None
                || is_oof_box(tree, idx)
                || tree.context.content_limit_probes.contains(&idx)
                || !is_plain_ratio_box(tree, idx)
            {
                return None;
            }
            let dependence = containing_block_dependence(tree, idx);
            (!dependence.others).then_some((child, dependence.height))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let items = candidates
        .iter()
        .map(|&(child, _)| child)
        .collect::<Vec<_>>();
    let independent = candidates
        .iter()
        .filter(|&&(_, height_depends)| !height_depends)
        .map(|&(child, _)| child)
        .collect::<Vec<_>>();
    let no_area = Size {
        width: 0.0,
        height: 0.0,
    };
    let mut entries = ratio_stated_size_clamps(tree, &independent, no_area);
    for &item in &items {
        entries.extend(ratio_max_size_overrides(tree, usize::from(item), no_area));
    }
    entries.extend(ratio_width_floors(tree, &independent, no_area));
    let overridden = entries.iter().map(|(key, _)| *key).collect::<HashSet<_>>();
    let items = items
        .into_iter()
        .map(usize::from)
        .filter(|&idx| overridden.contains(&tree.nodes.box_key(idx).expect("live grid item")))
        .collect();
    (items, entries)
}

/// Run `layout`, the layout of the grid `node_id`, with the overrides of
/// [`grid_item_ratio_overrides`] in place for the items they name.
///
/// The overrides change the sizes of the items and so what their boxes measure,
/// so each item's caches are kept apart while they last. A grid that runs its
/// algorithm on the axes of its own writing mode is not laid out with them.
pub(super) fn with_grid_item_ratio_overrides(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    layout: impl FnOnce(&mut LayoutSession<'_>) -> LayoutOutput,
) -> LayoutOutput {
    let (items, entries) = grid_item_ratio_overrides(tree, node_id);
    if entries.is_empty() {
        return layout(tree);
    }
    with_saved_probe_caches(tree, items.len(), |tree, saved| {
        for idx in items {
            saved.push((idx, tree.take_layout_cache(idx)));
        }
        tree.push_local_overrides(entries);
        layout(tree)
    })
}

/// Whether the table `idx` takes its width from its style alone: a table with
/// `table-layout: fixed` and a `width` sizes its columns from that width and the
/// first row, whatever its cells hold (CSS 2.1 §17.5.2.1). Measuring it without
/// its `width` would use the automatic algorithm instead, so the width of its
/// content says nothing about the narrowest it can be.
fn ignores_content_for_width(tree: &LayoutSession<'_>, idx: usize) -> bool {
    tree.nodes[idx].table_layout == TableLayoutValue::Fixed
        && !tree.physical_style(idx).size().width.is_auto()
}

/// Clamp an out-of-flow preliminary width to its installed min/max sizes,
/// including box-sizing adjustments.
fn clamp_known_width_to_style(
    tree: &LayoutSession<'_>,
    idx: usize,
    parent_width: Option<f32>,
    known: f32,
) -> f32 {
    let style = tree.physical_style(idx);
    let adjustment = box_sizing_adjustment(tree, idx, parent_width.unwrap_or(0.0));
    let minimum = style
        .min_size()
        .width
        .maybe_resolve(parent_width)
        .map(|width| width + adjustment)
        .unwrap_or(0.0);
    let maximum = style
        .max_size()
        .width
        .maybe_resolve(parent_width)
        .map(|width| width + adjustment)
        .unwrap_or(f32::INFINITY)
        .max(minimum);
    known.max(minimum).min(maximum)
}

/// Clamp an out-of-flow preliminary height to its installed min/max sizes,
/// including box-sizing adjustments.
fn clamp_known_height_to_style(
    tree: &LayoutSession<'_>,
    idx: usize,
    parent_height: Option<f32>,
    parent_width: Option<f32>,
    known: f32,
) -> f32 {
    let style = tree.physical_style(idx);
    let adjustment = box_sizing_height_adjustment(tree, idx, parent_width.unwrap_or(0.0));
    let minimum = style
        .min_size()
        .height
        .maybe_resolve(parent_height)
        .map(|height| height + adjustment)
        .unwrap_or(0.0);
    let maximum = style
        .max_size()
        .height
        .maybe_resolve(parent_height)
        .map(|height| height + adjustment)
        .unwrap_or(f32::INFINITY)
        .max(minimum);
    known.max(minimum).min(maximum)
}

fn capture_oof_layout_inputs<R>(
    tree: &mut LayoutSession<'_>,
    dispatch: &mut impl FnMut(&mut LayoutSession<'_>) -> R,
    suppress_nested_prepasses: bool,
) -> HashMap<usize, LayoutInput> {
    let capture_depth = tree.context.oof_content_limit_inputs.len();
    let prepass_depth = tree.context.oof_content_limit_prepass_depth;
    tree.context.oof_content_limit_inputs.push(HashMap::new());
    if suppress_nested_prepasses {
        tree.context.oof_content_limit_prepass_depth += 1;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = dispatch(tree);
    }));
    tree.context.oof_content_limit_prepass_depth = prepass_depth;
    let captured = tree
        .context
        .oof_content_limit_inputs
        .pop()
        .expect("OOF layout input capture was pushed above");
    tree.context
        .oof_content_limit_inputs
        .truncate(capture_depth);
    match result {
        Ok(()) => captured,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Give `style`, a copy of the style of the block-flow child `child`, the
/// lengths the keyword `min-width` and `max-width` of the child stand for when
/// its parent offers it the room `inputs` describe.
///
/// The parent sizes the child, and prepares the block context the child's
/// lines are laid out in, before the child is laid out; it must see the width
/// the limits leave the child.
pub(super) fn resolve_width_in_style(
    tree: &mut LayoutSession<'_>,
    child: NodeId,
    style: &mut Style,
    inputs: &LayoutInput,
) {
    let idx = usize::from(child);
    // The parent resolves a `stretch` width itself, in the room it finds for
    // the child.
    let limits = tree.nodes[idx].content_limits().without_stretch_widths();
    if !limits.has_width() || !applies(tree, idx, &limits) {
        return;
    }
    let bounds = scoped(tree, |tree| {
        resolved_width_bounds(tree, child, &limits, inputs)
    });
    let adjustment = box_sizing_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
    for entry in bounds.overrides(true, adjustment) {
        entry
            .apply_physical_sizing(style)
            .expect("local sizing bound");
    }
}

/// The border-box minimum and maximum a keyword `min-height` and
/// `max-height` stand for along the inline axis of a vertical box; `None` for
/// a limit that is no keyword.
pub(crate) type InlineBounds = (Option<f32>, Option<f32>);

/// The border-box heights the keyword `min-height` and `max-height` of the
/// vertical block child `node` of a vertical paragraph root stand for, as a
/// minimum and a maximum; `None` for a limit that is no keyword. The root sets
/// the inline size of the child, its physical height, before the child is laid
/// out, and lays out the lines of the child at that size, so it resolves the
/// keywords itself (CSS Sizing 3 §5.1). `parent_size` is the containing block
/// the root offers, whose physical height is its inline size, and `room` the
/// border-box size the root leaves the child, which a `fit-content` limit is
/// offered.
pub(crate) fn vertical_child_inline_bounds(
    tree: &mut LayoutSession<'_>,
    node: usize,
    parent_size: Size<Option<f32>>,
    room: f32,
) -> InlineBounds {
    let limits = tree.nodes[node].content_limits();
    if !limits.has_height()
        || !applies(tree, node, &limits)
        || !resolves_on_vertical_axes(tree, node)
    {
        return (None, None);
    }
    let inputs = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size {
            width: false,
            height: false,
        },
        parent_size,
        available_space: Size {
            width: parent_size
                .width
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: parent_size
                .height
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let bounds = scoped(tree, |tree| {
        vertical_inline_bounds(tree, NodeId::from(node), &limits, &inputs, Some(room))
    });
    (bounds.min, bounds.max)
}

/// Run `f`, a layout of the vertical box `node` at an inline size its
/// vertical paragraph root held within the `bounds`
/// [`vertical_child_inline_bounds`] gave, so that the box takes those bounds
/// rather than resolve its keywords again against that size.
pub(crate) fn with_inline_limits_from_parent<R>(
    tree: &mut LayoutSession<'_>,
    node: usize,
    bounds: InlineBounds,
    f: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    tree.context.inline_limits_from_parent.push((node, bounds));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(tree)));
    tree.context.inline_limits_from_parent.pop();
    result.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// Put the lengths a `stretch` `min-height` and `max-height` of the block child
/// `child` stand for in `style`, when its parent, whose content box is `basis`
/// wide, offers it `room` for a `stretch` height (see [`stretch_fit_height`]).
///
/// The box lays itself out with these lengths in its style; a parent that
/// sizes an `auto` width through the aspect ratio of the box needs them too,
/// as the ratio carries a bound across to the width (CSS Sizing 4 §5.1).
pub(crate) fn resolve_stretch_height_limits_in_style(
    tree: &LayoutSession<'_>,
    child: NodeId,
    style: &mut Style,
    room: Option<f32>,
    basis: f32,
) {
    let idx = usize::from(child);
    let limits = tree.nodes[idx].content_limits();
    let Some(room) = room else {
        return;
    };
    if style.aspect_ratio.is_none()
        || !(is_stretch(limits.min.height) || is_stretch(limits.max.height))
        || !applies(tree, idx, &limits)
    {
        return;
    }
    let bounds = Bounds {
        min: is_stretch(limits.min.height).then_some(room),
        max: is_stretch(limits.max.height).then_some(room),
    };
    let adjustment = box_sizing_height_adjustment(tree, idx, basis);
    for entry in bounds.overrides(false, adjustment) {
        entry
            .apply_physical_sizing(style)
            .expect("local sizing bound");
    }
}

/// Run `f` with the lengths the keyword `min-width` and `max-width` of the
/// block child `node` stand for in its style, when its parent, whose content
/// box `parent_size` describes, offers it `room` for an `auto` width.
///
/// A paragraph root sizes its block children itself, from the child's style
/// and before the child is laid out.
pub(crate) fn with_width_limits<R>(
    tree: &mut LayoutSession<'_>,
    node: usize,
    parent_size: Size<Option<f32>>,
    room: f32,
    f: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    let limits = tree.nodes[node].content_limits();
    if !limits.has_width() || !applies(tree, node, &limits) {
        return f(tree);
    }
    let inputs = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size {
            width: false,
            height: false,
        },
        parent_size,
        available_space: Size {
            width: AvailableSpace::Definite(room),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    let bounds = scoped(tree, |tree| {
        resolved_width_bounds(tree, NodeId::from(node), &limits, &inputs)
    });
    let adjustment = box_sizing_adjustment(tree, node, parent_size.width.unwrap_or(0.0));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_size_overrides(tree, node, bounds.overrides(true, adjustment), f)
    }));
    match result {
        Ok(value) => value,
        Err(payload) => {
            tree.layout_dirty = true;
            tree.context.content_limit_measures.clear();
            std::panic::resume_unwind(payload)
        }
    }
}

/// Resolve intrinsic min/max constraints on the in-flow children of a
/// flex/grid container before Taffy reads their styles to build item records.
/// The resolved values stay installed while the parent algorithm lays out the
/// children, then their styles and caches are restored.
pub(super) fn with_item_content_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    parent_size: Size<Option<f32>>,
    dispatch: impl FnMut(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    with_item_content_limits_for_parent_sizes(tree, node_id, inputs, |_| parent_size, dispatch)
}

/// The in-flow items held to their explicit minimum while measuring the
/// min-content inline size of the grid container `node_id`.
///
/// An item with an auto preferred inline size contributes its minimum size
/// under this constraint (CSS Grid 2 section 11.5). The algorithm otherwise
/// takes its min-content contribution, so the probe temporarily sets the
/// item's preferred inline size to its minimum. All inputs and overrides
/// here use physical axes, outside the grid's writing-mode adapter.
fn items_held_to_minimum_inline_size(
    tree: &LayoutSession<'_>,
    node_id: NodeId,
    inputs: &LayoutInput,
    vertical: bool,
) -> Vec<(usize, f32)> {
    let (known, space) = if vertical {
        (
            inputs.known_dimensions.height,
            inputs.available_space.height,
        )
    } else {
        (inputs.known_dimensions.width, inputs.available_space.width)
    };
    if inputs.run_mode != RunMode::ComputeSize
        || known.is_some()
        || !matches!(space, AvailableSpace::MinContent)
        || !columns_have_no_content_minimum(&tree.physical_style(usize::from(node_id)))
    {
        return Vec::new();
    }
    tree.child_ids(node_id)
        .filter_map(|child| {
            let idx = usize::from(child);
            if tree.nodes[idx].layout_display() == Display::None
                || is_oof_box(tree, idx)
                || tree.context.content_limit_probes.contains(&idx)
            {
                return None;
            }
            let style = tree.physical_style(idx);
            let (preferred, minimum) = if vertical {
                (style.size().height, style.min_size().height)
            } else {
                (style.size().width, style.min_size().width)
            };
            // Replaced items keep their natural ratio in the authored-style
            // layout that follows, even when that size overflows the track.
            if !preferred.is_auto() || super::is_scroll_container(style.overflow()) {
                return None;
            }
            // Height keywords are retained separately from their auto bridge
            // representation. Min/max-content are not auto contributions;
            // fit-content depends on the available space and uses this probe,
            // then regains its authored size in the final layout.
            if vertical
                && matches!(
                    tree.retained_height_keyword(idx),
                    Some(
                        raikiri_style::ContentSizeKeyword::MinContent
                            | raikiri_style::ContentSizeKeyword::MaxContent
                    )
                )
            {
                return None;
            }
            // Cyclic percentages, including those inside calc(), resolve
            // against zero only for the intrinsic contribution. The authored
            // expression is restored for the final track-based size.
            let minimum = match minimum.expand() {
                ExpandedLengthPercentageAuto::Length(minimum) => minimum,
                ExpandedLengthPercentageAuto::Percent(_) => 0.0,
                ExpandedLengthPercentageAuto::Calc(_) => {
                    crate::layout::used_style_length_percentage_auto(minimum, 0.0)?.max(0.0)
                }
                _ => return None,
            };
            Some((idx, minimum))
        })
        .collect()
}

/// Measure the min-content inline size of grid `node_id` with the items
/// [`items_held_to_minimum_inline_size`] names held to their minimum.
///
/// That size is measured alone: an item held to its minimum can be narrower
/// than another item in the same track. Other measures run at the resulting
/// inline size with every item restored to its authored style.
pub(super) fn with_grid_item_content_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    parent_size: Size<Option<f32>>,
    mut dispatch: impl FnMut(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let vertical = super::grid_oof::right_to_left(tree, usize::from(node_id)).is_some();
    let held = items_held_to_minimum_inline_size(tree, node_id, &inputs, vertical);
    if held.is_empty() {
        return with_resolved_grid_item_limits(tree, node_id, inputs, parent_size, dispatch);
    }
    let axis = if vertical {
        RequestedAxis::Vertical
    } else {
        RequestedAxis::Horizontal
    };
    let inline_inputs = LayoutInput { axis, ..inputs };
    // Keep the probe's item caches separate without advancing the generation:
    // a generation change repeats nested intrinsic work at every parent size.
    let inline_output = scoped(tree, |tree| {
        with_saved_probe_caches(tree, held.len(), |tree, saved| {
            for &(idx, minimum) in &held {
                let key = tree.nodes.box_key(idx).expect("live grid item");
                let inline_size = OwnedPropertyOverride::length(
                    if vertical {
                        LengthProperty::Height
                    } else {
                        LengthProperty::Width
                    },
                    raikiri_style::ComputedLengthPercentageOrAuto::Px(minimum),
                    true,
                )
                .expect("resolved pixel inline size");
                saved.push((idx, tree.take_layout_cache(idx)));
                tree.push_local_overrides(vec![(key, inline_size)]);
            }
            with_resolved_grid_item_limits(tree, node_id, inline_inputs, parent_size, &mut dispatch)
        })
    });
    if inputs.axis == axis {
        return inline_output;
    }
    let mut inputs = inputs;
    if vertical {
        let height = inline_output.size.height;
        inputs.known_dimensions.height = Some(height);
        inputs.known_dimensions_are_definite.height = true;
        inputs.available_space.height = AvailableSpace::Definite(height);
    } else {
        let width = inline_output.size.width;
        inputs.known_dimensions.width = Some(width);
        inputs.known_dimensions_are_definite.width = true;
        inputs.available_space.width = AvailableSpace::Definite(width);
    }
    with_resolved_grid_item_limits(tree, node_id, inputs, parent_size, dispatch)
}

/// Resolve percentage fit-content and `stretch` limits on grid items against
/// the grid area sizes from a preliminary track layout, then lay out the grid
/// with those resolved limits installed.
fn with_resolved_grid_item_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    parent_size: Size<Option<f32>>,
    mut dispatch: impl FnMut(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let children = tree.child_ids(node_id).collect::<Vec<_>>();
    let has_percentage_limit = children.iter().any(|&child| {
        let idx = usize::from(child);
        let limits = tree.nodes[idx].content_limits();
        applies_to_parent_item(tree, idx, &limits) && has_area_relative_limit(&limits)
    });
    if !has_percentage_limit {
        return with_item_content_limits(tree, node_id, inputs, parent_size, dispatch);
    }

    let cache_indices = children
        .iter()
        .map(|&child| usize::from(child))
        .filter(|&idx| {
            let limits = tree.nodes[idx].content_limits();
            applies_to_parent_item(tree, idx, &limits)
        })
        .collect::<Vec<_>>();
    let saved_caches = cache_indices
        .into_iter()
        .map(|idx| (idx, tree.take_layout_cache(idx)))
        .collect::<Vec<_>>();

    tree.context.grid_layout_info.remove(&usize::from(node_id));
    let _ = dispatch(tree, node_id, inputs);
    let area_bases = grid_item_area_bases(tree, node_id);
    for &(idx, _) in &saved_caches {
        tree.nodes[idx].cache = LayoutCache::new();
    }

    let output = with_item_content_limits_for_parent_sizes(
        tree,
        node_id,
        inputs,
        |idx| area_bases.get(&idx).copied().unwrap_or(parent_size),
        dispatch,
    );
    for (idx, cache) in saved_caches.into_iter().rev() {
        tree.restore_layout_cache(idx, cache);
    }
    output
}

/// Resolve `stretch` cross-axis limits on the items of flex container
/// `node_id` against the cross size of the flex line each item sits on, then
/// lay out the container with those limits installed.
///
/// CSS Flexbox 1 §9.4 sizes an item along the cross axis in two steps: its
/// hypothetical cross size decides the size of its line, and the item is then
/// laid out in that line. A `stretch` limit therefore first resolves against
/// the inner cross size of the container ([`with_item_content_limits`]), and
/// again against the line that layout produced. Lines differ from the
/// container only in a multi-line container, or in a single-line one whose
/// cross size is not definite. A container on the axes of a vertical writing
/// mode keeps the limits resolved against the container.
///
/// The second layout lays the items out again with the new limits, which the
/// flex algorithm also reads to break and size the lines. An item whose new
/// size changes where the lines break (text that wraps differently in a wider
/// column, say) is not sized against its line again.
pub(super) fn with_flex_line_item_limits(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    parent_size: Size<Option<f32>>,
    mut dispatch: impl FnMut(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let parent = usize::from(node_id);
    let style = tree.physical_style(parent);
    let row = style.flex_direction_is_row();
    let shares_room = shares_free_room(&style);
    let container_cross = if row {
        parent_size.height
    } else {
        parent_size.width
    };
    if inputs.run_mode != RunMode::PerformLayout
        || (!style.flex_wraps() && container_cross.is_some())
        || super::block_right_to_left(tree, parent).is_some()
    {
        return with_item_content_limits(tree, node_id, inputs, parent_size, dispatch);
    }
    let container_align = style.align_items();
    let stretched_items = tree
        .child_ids(node_id)
        .map(usize::from)
        .filter(|&idx| {
            let limits = tree.nodes[idx].content_limits();
            let (min, max) = cross_limits(&limits, row);
            tree.nodes[idx].layout_display() != Display::None
                && !is_oof_box(tree, idx)
                && applies_to_parent_item(tree, idx, &limits)
                && (is_stretch(min) || is_stretch(max))
                && !fills_its_line(tree, idx, row, container_align)
        })
        .collect::<HashSet<_>>();
    if stretched_items.is_empty() {
        return with_item_content_limits(tree, node_id, inputs, parent_size, dispatch);
    }

    tree.context
        .flex_line_requests
        .insert(parent, stretched_items);
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_item_content_limits(tree, node_id, inputs, parent_size, &mut dispatch)
    }));
    tree.context.flex_line_requests.remove(&parent);
    let lines = tree.context.flex_item_lines.remove(&parent);
    let output = first.unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    let Some(lines) = lines else {
        return output;
    };
    if shares_room && lines.free_room > SAME_EDGE && !every_line_holds_its_share(tree, &lines, row)
    {
        return output;
    }
    // Every item resolves its limits against its line in the next layout,
    // also one already at its line size: its minimum is what keeps the line
    // at that size there.
    let rooms = lines
        .aligned
        .iter()
        .map(|(&idx, room)| (idx, (!row, room.size())))
        .collect::<HashMap<_, _>>();
    if !rooms.iter().any(|(&idx, &(_, line))| {
        line_changes_item(tree, idx, row, line, container_cross, parent_size.width)
    }) {
        return output;
    }
    tree.context.flex_line_stretch_rooms.extend(rooms.iter());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_item_content_limits(tree, node_id, inputs, parent_size, dispatch)
    }));
    for idx in rooms.keys() {
        tree.context.flex_line_stretch_rooms.remove(idx);
    }
    result.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// Whether the flex container with `style` shares the room its lines leave
/// free between them: a multi-line container with `align-content: normal` or
/// `stretch`.
pub(super) fn shares_free_room(style: &LayoutStyleView<'_>) -> bool {
    style.flex_wraps()
        && matches!(
            style.align_content().keyword,
            AlignContentKeyword::Normal | AlignContentKeyword::Stretch
        )
}

/// Whether the flex item `idx` is stretched to the cross size of its line:
/// an `auto` cross size, no `auto` cross margin and `stretch` alignment. Its
/// size is its line already, and the lines are found by placing the items at
/// either end of their line, which an item that fills it cannot show.
fn fills_its_line(
    tree: &LayoutSession<'_>,
    idx: usize,
    row: bool,
    container_align: AlignItems,
) -> bool {
    use raikiri_layout_style::values::AlignItemsKeyword;
    let style = tree.physical_style(idx);
    let margin = style.margin();
    let (size, auto_margin) = if row {
        (
            style.size().height,
            margin.top.is_auto() || margin.bottom.is_auto(),
        )
    } else {
        (
            style.size().width,
            margin.left.is_auto() || margin.right.is_auto(),
        )
    };
    let keyword = style.align_self().unwrap_or(container_align).keyword;
    let stretched = matches!(
        keyword,
        AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch
    );
    size.is_auto() && !auto_margin && stretched
}

/// The `min-*` and `max-*` limits of an item along the cross axis of a flex
/// container whose main axis runs along its rows when `row`.
fn cross_limits(limits: &ContentLimits, row: bool) -> (Dimension, Dimension) {
    if row {
        (limits.min.height, limits.max.height)
    } else {
        (limits.min.width, limits.max.width)
    }
}

/// Whether resolving the `stretch` cross limits of the flex item `idx`
/// against its `line` rather than the `container` cross size would change the
/// cross size the item was just laid out at: a minimum that would raise it, a
/// maximum that would cut it, or a maximum that held it and would now let it
/// grow. Margins resolve against the container's `width`, an `auto` margin
/// counting for nothing.
fn line_changes_item(
    tree: &LayoutSession<'_>,
    idx: usize,
    row: bool,
    line: f32,
    container: Option<f32>,
    width: Option<f32>,
) -> bool {
    if container.is_some_and(|cross| (line - cross).abs() <= SAME_EDGE) {
        return false;
    }
    let limits = tree.nodes[idx].content_limits();
    let (min, max) = cross_limits(&limits, row);
    let layout = tree.nodes[idx].layout;
    let size = if row {
        layout.size.height
    } else {
        layout.size.width
    };
    let stretched = stretch_in_flex_line(tree, idx, width, line, !row);
    let held = container
        .map(|cross| stretch_in_flex_line(tree, idx, width, cross, !row))
        .is_some_and(|cap| (size - cap).abs() <= SAME_EDGE && stretched > cap + SAME_EDGE);
    (is_stretch(min) && size < stretched - SAME_EDGE)
        || (is_stretch(max) && (size > stretched + SAME_EDGE || held))
}

/// Whether each line of a container larger than its lines can keep the
/// share of the free room it was given when the container is laid out again
/// with limits resolved against its lines.
///
/// `align-content: normal` or `stretch` shares the free room equally between
/// the lines. The flex algorithm sizes a line from the limits its items have,
/// so a line keeps its share only through a `stretch` minimum of an item now
/// resolved against the shared size. A line without one would hand its share
/// to the others, and the lines after it would move; the items then keep the
/// limits resolved against the container.
fn every_line_holds_its_share(
    tree: &LayoutSession<'_>,
    lines: &crate::layout::context::FlexItemLines,
    row: bool,
) -> bool {
    // Every line takes the same share; the largest difference is the share
    // with the least rounding in it.
    let share = lines
        .aligned
        .iter()
        .filter_map(|(idx, room)| Some(room.size() - lines.packed.get(idx)?.size()))
        .fold(0.0_f32, f32::max);
    let held = lines
        .aligned
        .iter()
        .filter(|&(&idx, _)| is_stretch(cross_limits(&tree.nodes[idx].content_limits(), row).0))
        .map(|(_, room)| room.line)
        .collect::<HashSet<_>>();
    share > SAME_EDGE && held.len() as f32 == (lines.free_room / share).round()
}

/// The sizes of a flex or grid item `idx` that its container resolves before
/// reading the item's style.
struct ItemLimits {
    /// The keyword `min-*` and `max-*` sizes the item states, and the
    /// `min-content` minimum a flex item with an aspect ratio stands for when
    /// it states none ([`RatioMinimum`]).
    limits: ContentLimits,
    ratio_minimum: Option<RatioMinimum>,
}

impl ItemLimits {
    fn new(
        tree: &LayoutSession<'_>,
        container: usize,
        idx: usize,
        parent_size: Size<Option<f32>>,
    ) -> Self {
        let mut limits = tree.nodes[idx].content_limits();
        let ratio_minimum = (tree.nodes[container].formatting_context == FormattingContext::Flex)
            .then(|| ratio_minimum(tree, container, idx, parent_size, &limits))
            .flatten();
        match ratio_minimum {
            Some(RatioMinimum { width: true, .. }) => limits.min.width = Dimension::min_content(),
            Some(RatioMinimum { width: false, .. }) => limits.min.height = Dimension::min_content(),
            None => {}
        }
        Self {
            limits,
            ratio_minimum,
        }
    }
}

/// The automatic minimum size of a flex item that has a preferred aspect ratio
/// and has a size across the main axis of its container, stated or given by
/// the container stretching it.
///
/// Such an item takes its size along the main axis from the ratio, and the
/// layout library holds its automatic minimum size down to that size. The
/// minimum is the min-content size of the item along the main axis, which
/// grows past the size the ratio gives when the content is larger (CSS
/// Flexbox 1 §4.5, CSS Sizing 4 §5.1). The item is therefore given a
/// `min-content` minimum along the main axis, capped by the size it states
/// there and by its `max-*` (and, along a column, by what the limits across
/// the item carry over the ratio), and a minimum of zero across it so that
/// the first does not carry across the ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RatioMinimum {
    /// Whether the main axis of the container is the width.
    width: bool,
    /// Whether the item leaves its minimum across the main axis `auto`.
    cross_is_auto: bool,
    /// The border-box size along the main axis that the ratio gives the size
    /// the item states across it, within its `min-*` and `max-*` there.
    transferred: f32,
    /// The same for the `min-*` and the `max-*` across the item alone. They
    /// bound the height of the content of a column item, but not the width of
    /// the content of a row item, which is laid out wider than the ratio gives.
    transferred_bounds: (Option<f32>, Option<f32>),
    /// The size the item states along the main axis and its `max-*` there, in
    /// the box-sizing box of the style, where they resolve.
    stated: Option<f32>,
    max: Option<f32>,
    /// The size across the main axis that the container gives an item that
    /// states none, in the box-sizing box of the style and within its `min-*`
    /// and `max-*` there. The item states it while its minimum is measured and
    /// while it is laid out, so that it takes the paths of an item that states
    /// its size across: its content is not cut by the `max-*` across, which
    /// the ratio would carry to the main axis.
    stretched: Option<f32>,
}

/// The [`RatioMinimum`] of the flex item `idx` of `container`, if the item
/// has one. `limits` are the keyword sizes the item states.
fn ratio_minimum(
    tree: &LayoutSession<'_>,
    container: usize,
    idx: usize,
    parent_size: Size<Option<f32>>,
    limits: &ContentLimits,
) -> Option<RatioMinimum> {
    if tree.nodes[idx].layout_display() == Display::None || is_oof_box(tree, idx) {
        return None;
    }
    let item = tree.physical_style(idx);
    let ratio = item.stated_aspect_ratio()?;
    if is_replaced_content(tree, idx) || tree.container_is_vertical(idx) {
        return None;
    }
    // A scroll container has no content-based minimum size, nor does an item
    // with size containment along the main axis, which the zero minimum along
    // the main axis covers.
    if super::is_scroll_container(item.overflow()) || tree.zero_min_main_axis(idx).is_some() {
        return None;
    }
    let width = tree.physical_style(container).flex_direction_is_row();
    let (size, min_size, max_size) = (item.size(), item.min_size(), item.max_size());
    let (main, cross, cross_bounds, main_minimum, cross_minimum, bases) = if width {
        (
            (size.width, max_size.width, limits.max.width),
            size.height,
            (min_size.height, max_size.height),
            (min_size.width.is_auto(), limits.min.width.is_auto()),
            (min_size.height.is_auto(), limits.min.height.is_auto()),
            (parent_size.width, parent_size.height),
        )
    } else {
        (
            (size.height, max_size.height, limits.max.height),
            size.width,
            (min_size.width, max_size.width),
            (min_size.height.is_auto(), limits.min.height.is_auto()),
            (min_size.width.is_auto(), limits.min.width.is_auto()),
            (parent_size.height, parent_size.width),
        )
    };
    let (main_basis, cross_basis) = bases;
    let (main, main_max, main_max_keyword) = main;
    let states_main = matches!(
        main.expand(),
        ExpandedDimension::Auto
            | ExpandedDimension::Length(_)
            | ExpandedDimension::Percent(_)
            | ExpandedDimension::Calc(_)
    );
    // A keyword `max-*` is measured with the box, which the minimum would
    // have to be capped by.
    if !states_main || main_minimum != (true, true) || !main_max_keyword.is_auto() {
        return None;
    }
    // The ratio relates the content boxes when the box sizes its content, or
    // the ratio says `auto`, and the border boxes otherwise.
    let content_sized = item.box_sizing() == BoxSizing::ContentBox;
    let relates_content = content_sized || tree.nodes[idx].ratio_in_content_box;
    let basis = Some(parent_size.width.unwrap_or(0.0));
    let edges =
        (item.padding().resolve_or_zero(basis) + item.border().resolve_or_zero(basis)).sum_axes();
    let (edges_main, edges_cross) = if width {
        (edges.width, edges.height)
    } else {
        (edges.height, edges.width)
    };
    let stated_cross = cross.maybe_resolve(cross_basis);
    let mut cross = match stated_cross {
        Some(cross) => cross,
        None => {
            let stretched = stretched_cross_size(tree, container, idx, cross, width, parent_size)?;
            (stretched - if content_sized { edges_cross } else { 0.0 }).max(0.0)
        }
    };
    let bounds = (
        cross_bounds.0.maybe_resolve(cross_basis),
        cross_bounds.1.maybe_resolve(cross_basis),
    );
    if let Some(max) = bounds.1 {
        cross = cross.min(max);
    }
    if let Some(min) = bounds.0 {
        cross = cross.max(min);
    }
    let carry = |cross: f32| {
        let border_box = cross + if content_sized { edges_cross } else { 0.0 };
        let related = if relates_content {
            (border_box - edges_cross).max(0.0)
        } else {
            border_box
        };
        let main = if width {
            related * ratio
        } else {
            related / ratio
        };
        if relates_content {
            main + edges_main
        } else {
            main
        }
    };
    let box_sizing_edges = if content_sized { edges_main } else { 0.0 };
    Some(RatioMinimum {
        width,
        cross_is_auto: cross_minimum == (true, true),
        stated: main
            .maybe_resolve(main_basis)
            .map(|stated| stated + box_sizing_edges),
        max: main_max
            .maybe_resolve(main_basis)
            .map(|max| max + box_sizing_edges),
        transferred: carry(cross),
        transferred_bounds: if width {
            (None, None)
        } else {
            (bounds.0.map(carry), bounds.1.map(carry))
        },
        stretched: stated_cross.is_none().then_some(cross),
    })
}

/// The border-box size across the main axis that the flex container
/// `container` gives its item `idx` by stretching it, or `None` where the item
/// does not take its size across from the container.
///
/// A container that may form more than one line, or has no definite size
/// across, leaves the size across to the line, and an item with a vertical
/// writing mode is sized by its own axes. An `auto` size across is
/// stretched when the alignment of the item says `stretch` or `normal` and
/// neither of its margins across is `auto` (CSS Flexbox 1 §9.4), and a `stretch`
/// size across whatever the alignment says. Either takes the size of the
/// container across, less the margins.
fn stretched_cross_size(
    tree: &LayoutSession<'_>,
    container: usize,
    idx: usize,
    cross: Dimension,
    width: bool,
    parent_size: Size<Option<f32>>,
) -> Option<f32> {
    let container = tree.physical_style(container);
    if container.flex_wraps() || tree.has_vertical_writing_mode(idx) {
        return None;
    }
    let room = if width {
        parent_size.height
    } else {
        parent_size.width
    }?;
    let item = tree.physical_style(idx);
    let margin = item.margin();
    let (start, end) = if width {
        (margin.top, margin.bottom)
    } else {
        (margin.left, margin.right)
    };
    if !matches!(
        cross.expand(),
        ExpandedDimension::Auto
            | ExpandedDimension::Stretch
            | ExpandedDimension::Percent(_)
            | ExpandedDimension::Calc(_)
    ) {
        return None;
    }
    if cross.expand() != ExpandedDimension::Stretch
        && !alignment_stretches(&container, &item, width)
    {
        return None;
    }
    let side = |side: LengthPercentageAuto| side.resolve(parent_size.width).unwrap_or(0.0);
    Some((room - side(start) - side(end)).max(0.0))
}

/// Whether the alignment of the flex item `item` of `container` stretches it
/// across the main axis: `align-self`, or `align-items` of the container where
/// that is `auto`, says `stretch` or `normal`, and neither margin across is
/// `auto` (CSS Flexbox 1 §9.4). `width` is whether the main axis is the width,
/// which makes the top and bottom margins the ones across.
pub(super) fn alignment_stretches(
    container: &LayoutStyleView<'_>,
    item: &LayoutStyleView<'_>,
    width: bool,
) -> bool {
    let margin = item.margin();
    let (start, end) = if width {
        (margin.top, margin.bottom)
    } else {
        (margin.left, margin.right)
    };
    matches!(
        item.align_self().or(Some(container.align_items())),
        None | Some(AlignItems::STRETCH | AlignItems::NORMAL)
    ) && !start.is_auto()
        && !end.is_auto()
}

/// `minimum`, the content-based automatic minimum size of a flex item along
/// its main axis, no larger than the size the item states there or its
/// `max-*` (CSS Flexbox 1 §4.5). Sizes are border-box sizes.
///
/// An item that states both its sizes gets no size from the ratio, but its
/// content is still at least the size the ratio carries across from the size
/// it states there, as browsers lay it out.
fn capped_ratio_minimum(ratio_minimum: RatioMinimum, minimum: Option<f32>) -> Option<f32> {
    let minimum = match ratio_minimum.stated {
        Some(_) => minimum.map(|minimum| minimum.max(ratio_minimum.transferred)),
        None => minimum,
    };
    let (transferred_min, transferred_max) = ratio_minimum.transferred_bounds;
    // The content is bounded by what the limits across the item carry over the
    // ratio to the main axis; the lower bound wins.
    let minimum = minimum.map(|minimum| {
        let minimum = transferred_max.map_or(minimum, |max| minimum.min(max));
        transferred_min.map_or(minimum, |min| minimum.max(min))
    });
    [ratio_minimum.stated, ratio_minimum.max]
        .into_iter()
        .flatten()
        .fold(minimum, |minimum, cap| {
            minimum.map(|minimum| minimum.min(cap))
        })
}

fn zero_length(property: LengthProperty) -> OwnedPropertyOverride {
    px_length(property, 0.0)
}

fn px_length(property: LengthProperty, size: f32) -> OwnedPropertyOverride {
    OwnedPropertyOverride::length(
        property,
        raikiri_style::ComputedLengthPercentageOrAuto::Px(size),
        true,
    )
    .expect("resolved pixel bound")
}

/// The length `width` of `idx`, an item of the flex or grid container
/// `container`, when the item is a table that states one: the container sizes
/// the item along the table's inline axis by that width, in the sizes it
/// gathers before it lays the table out, so the table is not asked what width
/// it comes to.
///
/// A fixed table with a collapsed column shares the width it states among all
/// its columns before the collapsed ones are removed, so the width it comes to
/// is not one it could be given as its `width`: the stated width stays.
fn stated_table_item_width(tree: &LayoutSession<'_>, container: usize, idx: usize) -> Option<f32> {
    if !is_table_content_limits(tree, idx)
        || is_oof_box(tree, idx)
        || tree.has_vertical_writing_mode(idx)
        || tree.has_vertical_writing_mode(container)
        || (tree.nodes[idx].table_layout == TableLayoutValue::Fixed
            && crate::layout::table::has_collapsed_column(tree, idx))
    {
        return None;
    }
    match tree.physical_style(idx).size().width.expand() {
        ExpandedDimension::Length(stated) => Some(stated),
        _ => None,
    }
}

/// The `width`, and the `max-width` below it, that make the table `child` the
/// width it lays itself out at in the sizes its container gathers.
///
/// A table is never narrower than its columns, whatever `width` it states, and
/// a `min-width` or `max-width` keyword holds it to the width of its columns
/// (CSS Tables 3 §3, CSS 2.1 §17.5.2): the width it comes to is its own to
/// settle. The measure runs on the style the table states, so the overrides
/// are empty when the table comes to the width the container reads.
fn table_item_width_overrides(
    tree: &mut LayoutSession<'_>,
    child: NodeId,
    stated: f32,
    parent_size: Size<Option<f32>>,
) -> Vec<OwnedPropertyOverride> {
    let idx = usize::from(child);
    let maximum = tree
        .physical_style(idx)
        .max_size()
        .width
        .maybe_resolve(parent_size.width);
    let adjustment = box_sizing_adjustment(tree, idx, parent_size.width.unwrap_or(0.0));
    let along = item_probe_inputs(
        parent_size,
        Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        },
    );
    let key = MeasureKey::new(tree, idx, true, &along, Bounds::default(), None);
    let own = probe(tree, child, key, along, Vec::new()) - adjustment;
    if (own - stated).abs() <= TABLE_WIDTH_EPSILON {
        return Vec::new();
    }
    let mut overrides = vec![px_length(LengthProperty::Width, own.max(0.0))];
    if maximum.is_some_and(|maximum| maximum < own - TABLE_WIDTH_EPSILON) {
        overrides.push(px_length(LengthProperty::MaxWidth, own.max(0.0)));
    }
    overrides
}

/// The inputs of a measure of an item of a flex or grid container for its own
/// size, run before the container lays the item out.
fn item_probe_inputs(
    parent_size: Size<Option<f32>>,
    available_space: Size<AvailableSpace>,
) -> LayoutInput {
    LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size {
            width: false,
            height: false,
        },
        parent_size,
        available_space,
        vertical_margins_are_collapsible: Line::FALSE,
    }
}

/// Widths this close are the same width.
const TABLE_WIDTH_EPSILON: f32 = 0.001;

fn with_item_content_limits_for_parent_sizes(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: LayoutInput,
    mut parent_size_for_item: impl FnMut(usize) -> Size<Option<f32>>,
    mut dispatch: impl FnMut(&mut LayoutSession<'_>, NodeId, LayoutInput) -> LayoutOutput,
) -> LayoutOutput {
    let mut items = Vec::new();
    let mut tables = Vec::new();
    for child in tree.child_ids(node_id) {
        let idx = usize::from(child);
        let parent_size = parent_size_for_item(idx);
        let item = ItemLimits::new(tree, usize::from(node_id), idx, parent_size);
        if applies_to_parent_item(tree, idx, &item.limits) {
            items.push((child, parent_size, item));
        }
        if let Some(stated) = stated_table_item_width(tree, usize::from(node_id), idx) {
            tables.push((child, stated, parent_size));
        }
    }
    if items.is_empty() && tables.is_empty() {
        return dispatch(tree, node_id, inputs);
    }

    scoped(tree, |tree| {
        let mut saved_caches = Vec::with_capacity(items.len() + tables.len());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tree.with_overrides(Vec::new(), |tree| {
                for (child, stated, parent_size) in tables {
                    let overrides = table_item_width_overrides(tree, child, stated, parent_size);
                    if !overrides.is_empty() {
                        let idx = usize::from(child);
                        push_size_overrides(tree, idx, overrides);
                        saved_caches.push((idx, tree.take_layout_cache(idx)));
                    }
                }
                for (child, parent_size, item) in items {
                    let idx = usize::from(child);
                    let limits = item.limits;
                    let item_inputs = item_probe_inputs(
                        parent_size,
                        Size {
                            width: parent_size
                                .width
                                .map(AvailableSpace::Definite)
                                .unwrap_or(inputs.available_space.width),
                            height: parent_size
                                .height
                                .map(AvailableSpace::Definite)
                                .unwrap_or(inputs.available_space.height),
                        },
                    );

                    // A minimum the ratio of the item carries keeps the
                    // path below, which caps it at the stated size.
                    if item.ratio_minimum.is_none() && resolves_on_vertical_axes(tree, idx) {
                        // The inline axis of a vertical item is its height.
                        let height =
                            vertical_inline_bounds(tree, child, &limits, &item_inputs, None);
                        let adjustment = box_sizing_height_adjustment(
                            tree,
                            idx,
                            parent_size.width.unwrap_or(0.0),
                        );
                        push_size_overrides(tree, idx, height.overrides(false, adjustment));
                        let width = vertical_block_bounds(tree, child, &limits, &item_inputs);
                        let adjustment =
                            box_sizing_adjustment(tree, idx, parent_size.width.unwrap_or(0.0));
                        push_size_overrides(tree, idx, width.overrides(true, adjustment));
                        saved_caches.push((idx, tree.take_layout_cache(idx)));
                        tree.context.content_limit_probes.push(idx);
                        continue;
                    }
                    let ratio_is_redundant = if let Some((width, size)) = item
                        .ratio_minimum
                        .and_then(|minimum| Some((minimum.width, minimum.stretched?)))
                    {
                        let property = if width {
                            LengthProperty::Height
                        } else {
                            LengthProperty::Width
                        };
                        push_size_overrides(tree, idx, vec![px_length(property, size)]);
                        let basis = tree.physical_style(idx).flex_basis();
                        let main_parent = if width {
                            parent_size.width
                        } else {
                            parent_size.height
                        };
                        if basis.is_auto() {
                            item.ratio_minimum
                                .is_some_and(|minimum| minimum.stated.is_some())
                        } else {
                            basis.maybe_resolve(main_parent).is_some()
                        }
                    } else {
                        false
                    };
                    let mut width = if limits.has_width()
                        || (is_replaced_content(tree, idx) && limits.has_height())
                    {
                        resolved_width_bounds(tree, child, &limits, &item_inputs)
                    } else {
                        Bounds::default()
                    };
                    let width_adjustment =
                        box_sizing_adjustment(tree, idx, parent_size.width.unwrap_or(0.0));
                    if let Some(minimum) = item.ratio_minimum.filter(|minimum| minimum.width) {
                        width.min = capped_ratio_minimum(minimum, width.min);
                    }
                    push_size_overrides(tree, idx, width.overrides(true, width_adjustment));

                    if limits.has_height() {
                        let mut height =
                            resolved_height_bounds(tree, child, &limits, &item_inputs, width);
                        let height_adjustment = box_sizing_height_adjustment(
                            tree,
                            idx,
                            parent_size.width.unwrap_or(0.0),
                        );
                        if let Some(minimum) = item.ratio_minimum.filter(|minimum| !minimum.width) {
                            height.min = capped_ratio_minimum(minimum, height.min);
                        }
                        push_size_overrides(tree, idx, height.overrides(false, height_adjustment));
                    }
                    if let Some(minimum) =
                        item.ratio_minimum.filter(|minimum| minimum.cross_is_auto)
                    {
                        // Left `auto`, the minimum along the main axis would be
                        // carried across the aspect ratio into this one.
                        let cross = if minimum.width {
                            LengthProperty::MinHeight
                        } else {
                            LengthProperty::MinWidth
                        };
                        push_size_overrides(tree, idx, vec![zero_length(cross)]);
                    }

                    // Keep the ratio while measuring the automatic minimum:
                    // it may still supply a floor from the stretched cross size.
                    // Once that floor is installed, both axes are definite.
                    // The parent must not transfer a cross maximum through the
                    // ratio into a main maximum that shrinks the flex basis.
                    if ratio_is_redundant {
                        push_size_overrides(
                            tree,
                            idx,
                            vec![OwnedPropertyOverride::aspect_ratio(None)],
                        );
                    }
                    let cache = tree.take_layout_cache(idx);
                    tree.context.content_limit_probes.push(idx);
                    saved_caches.push((idx, cache));
                }

                dispatch(tree, node_id, inputs)
            })
        }));
        for (idx, cache) in saved_caches.into_iter().rev() {
            tree.restore_layout_cache(idx, cache);
        }
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

/// Whether a limit of `limits` resolves against the size of the area a grid
/// item sits in: a percentage `fit-content()` limit, or `stretch`.
fn has_area_relative_limit(limits: &ContentLimits) -> bool {
    [
        limits.min.width,
        limits.max.width,
        limits.min.height,
        limits.max.height,
    ]
    .into_iter()
    .any(|dimension| {
        is_stretch(dimension)
            || (matches!(
                dimension.expand(),
                ExpandedDimension::FitContentPercent(_) | ExpandedDimension::FitContentCalc(_)
            ) && dimension.uses_percentage())
    })
}

fn grid_item_area_bases(
    tree: &LayoutSession<'_>,
    node_id: NodeId,
) -> std::collections::HashMap<usize, Size<Option<f32>>> {
    let parent = usize::from(node_id);
    let Some(grid) = tree.context.grid_layout_info.get(&parent) else {
        return std::collections::HashMap::new();
    };
    let children = tree
        .child_ids(node_id)
        .filter(|&child| {
            let node = &tree.nodes[usize::from(child)];
            node.layout_display() != Display::None && node.layout_position() != Position::Absolute
        })
        .collect::<Vec<_>>();
    // The areas are on the layout axes of the grid, which are the physical
    // ones swapped in a vertical writing mode.
    let vertical = super::grid_oof::right_to_left(tree, parent).is_some();
    children
        .into_iter()
        .enumerate()
        .filter_map(|(item_index, child)| {
            let area = grid.item_area_size(item_index)?;
            let (width, height) = if vertical {
                (area.height, area.width)
            } else {
                (area.width, area.height)
            };
            Some((
                usize::from(child),
                Size {
                    width: Some(width),
                    height: Some(height),
                },
            ))
        })
        .collect()
}

/// The border-box bounds a keyword `min-*` and `max-*` size resolved to along
/// one axis.
#[derive(Clone, Copy, Default)]
struct Bounds {
    min: Option<f32>,
    max: Option<f32>,
}

impl Bounds {
    fn overrides(self, width: bool, adjustment: f32) -> Vec<OwnedPropertyOverride> {
        use LengthProperty::*;
        let (min, max) = if width {
            (MinWidth, MaxWidth)
        } else {
            (MinHeight, MaxHeight)
        };
        [(min, self.min), (max, self.max)]
            .into_iter()
            .filter_map(|(property, bound)| {
                bound.map(|bound| {
                    OwnedPropertyOverride::length(
                        property,
                        raikiri_style::ComputedLengthPercentageOrAuto::Px(
                            (bound - adjustment).max(0.0),
                        ),
                        true,
                    )
                    .expect("resolved pixel bound")
                })
            })
            .collect()
    }

    /// `size` within the bounds, the minimum winning over the maximum.
    fn apply(self, size: f32) -> f32 {
        let size = self.max.map_or(size, |max| size.min(max));
        self.min.map_or(size, |min| size.max(min))
    }
}

/// What a measure of a box is keyed by: the box, the axis measured, and
/// everything the layout it runs reads besides the box's contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MeasureKey {
    node: usize,
    publication_epoch: crate::layout::cache_context::CacheEpoch,
    pagination_transposed: bool,
    flex_intrinsic_probe: Option<usize>,
    width: bool,
    /// The basis a flex item's percentage edges were resolved against.
    edge_basis: Option<u32>,
    percentage_height_basis: Option<u32>,
    insets: [LengthIdentity; 8],
    cross_sizes: [Option<LengthIdentity>; 3],
    empty: bool,
    orthogonal_guard: bool,
    table_wrapper_height: bool,
    /// The minimum and maximum width the height is measured under.
    bounds: [Option<u32>; 2],
    known: [Option<u32>; 2],
    available: [(u8, u32); 2],
    parent: [Option<u32>; 2],
    /// The sizing mode is the content size, and the known sizes are definite.
    flags: [bool; 3],
}

impl MeasureKey {
    fn new(
        tree: &LayoutSession<'_>,
        node: usize,
        width: bool,
        inputs: &LayoutInput,
        bounds: Bounds,
        percentage_height_basis: Option<f32>,
    ) -> Self {
        let style = tree.physical_style(node);
        let (size, min_size, max_size) = (style.size(), style.min_size(), style.max_size());
        let (padding, border) = (style.padding(), style.border());
        // A vertical flex or grid container keeps the sizes across its block
        // size like any vertical box while that size is measured.
        let flex_grid =
            is_flex_grid_container(tree, node) && !(width && resolves_on_vertical_axes(tree, node));
        // Key only the cross-axis sizes that the probe deliberately preserves.
        let cross_sizes = if width && flex_grid {
            [None; 3]
        } else if width {
            [
                Some(size.height.identity()),
                Some(min_size.height.identity()),
                Some(max_size.height.identity()),
            ]
        } else if flex_grid {
            [Some(size.width.identity()), None, None]
        } else {
            [
                Some(size.width.identity()),
                Some(min_size.width.identity()),
                Some(max_size.width.identity()),
            ]
        };
        let edge_basis = if tree.nodes[node].formatting_context == FormattingContext::Inline {
            super::ifc_parent_inline_size(tree, node, inputs.parent_size)
        } else {
            tree.resolved_edge_basis(node)
        };
        let bits = |size: Option<f32>| size.map(f32::to_bits);
        let space = |space: AvailableSpace| match space {
            AvailableSpace::Definite(size) => (0, size.to_bits()),
            AvailableSpace::MinContent => (1, 0),
            AvailableSpace::MaxContent => (2, 0),
        };
        Self {
            node,
            publication_epoch: tree.layout_cache_context.publication_epoch(),
            pagination_transposed: tree.context.pagination_on_transposed_axes,
            flex_intrinsic_probe: tree.context.flex_intrinsic_probe,
            width,
            edge_basis: bits(edge_basis),
            percentage_height_basis: bits(percentage_height_basis),
            insets: [
                padding.top,
                padding.right,
                padding.bottom,
                padding.left,
                border.top,
                border.right,
                border.bottom,
                border.left,
            ]
            .map(LengthPercentage::identity),
            cross_sizes,
            empty: tree.context.size_contained_measure.last() == Some(&node),
            orthogonal_guard: tree.context.orthogonal_block_in_layout == Some(node),
            table_wrapper_height: tree.context.table_wrapper_height_owner == Some(node),
            bounds: [bits(bounds.min), bits(bounds.max)],
            known: [
                bits(inputs.known_dimensions.width),
                bits(inputs.known_dimensions.height),
            ],
            available: [
                space(inputs.available_space.width),
                space(inputs.available_space.height),
            ],
            parent: [
                bits(inputs.parent_size.width),
                bits(inputs.parent_size.height),
            ],
            flags: [
                inputs.sizing_mode == SizingMode::ContentSize,
                inputs.known_dimensions_are_definite.width,
                inputs.known_dimensions_are_definite.height,
            ],
        }
    }
}

/// Measure `node_id` as the layout the probe `inputs` describe, on an empty
/// cache that gives way to the entries the box had before, with the style
/// `neutral` leaves it. The measure is the width of the box when `key` is a
/// width measure, its height otherwise.
fn probe(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    key: MeasureKey,
    inputs: LayoutInput,
    neutral: Vec<OwnedPropertyOverride>,
) -> f32 {
    if let Some(&size) = tree.context.content_limit_measures.get(&key) {
        return size;
    }
    let idx = usize::from(node_id);
    #[cfg(test)]
    {
        tree.context.content_limit_measure_runs += 1;
    }
    let key_of_box = tree.nodes.box_key(idx).expect("live content-limit box");
    let neutral = neutral
        .into_iter()
        .map(|entry| (key_of_box, entry))
        .collect();
    let output = tree.with_measure_overrides(neutral, |tree| {
        tree.context.content_limit_probes.push(idx);
        let cache = tree.take_layout_cache(idx);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tree.compute_child_layout_with_block_ctx(node_id, inputs, None)
        }));
        tree.restore_layout_cache(idx, cache);
        tree.context.content_limit_probes.pop();
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    });
    let size = if key.width {
        output.size.width
    } else {
        output.size.height
    };
    // A measure taken under a style or a fragmentainer that only this layout
    // sets up is good only until the outermost keyword-size layout ends.
    if tree.transient_overrides_active()
        || !tree.context.fragmentation_stack.is_empty()
        || !tree.context.resolved_edge_bases.is_empty()
    {
        tree.context.content_limit_transient_measures.push(key);
    }
    tree.context.content_limit_measures.insert(key, size);
    size
}

/// Whether the box `idx` is a flex container that wraps its items onto lines
/// of a vertical main axis, on the axes of a horizontal writing mode.
pub(super) fn is_wrapping_column_flex(tree: &LayoutSession<'_>, idx: usize) -> bool {
    wraps_into_columns(tree, idx) && !tree.has_vertical_writing_mode(idx)
}

/// Whether the box `idx` is a flex container that wraps its items onto lines
/// along its block axis in a vertical writing mode: lines whose main axis is
/// horizontal, so that its width is its main size.
pub(super) fn is_vertical_wrapping_column_flex(tree: &LayoutSession<'_>, idx: usize) -> bool {
    wraps_into_columns(tree, idx) && tree.has_vertical_writing_mode(idx)
}

/// Whether the box `idx` is a flex container whose items wrap onto lines along
/// its block axis.
fn wraps_into_columns(tree: &LayoutSession<'_>, idx: usize) -> bool {
    let style = tree.physical_style(idx);
    tree.nodes[idx].formatting_context == FormattingContext::Flex
        && !style.flex_direction_is_row()
        && style.flex_wraps()
}

/// The border-box min-content width of the flex container `node_id` when it
/// wraps its items onto lines of a vertical main axis, which `inputs` ask for.
///
/// Taffy answers a min-content request with the sum of the widths of the
/// lines, which are as many as the height of the container makes them. A line
/// of such a container is as wide as its widest item, and the min-content
/// width of the container is the widest item of all, as if the height left
/// room for a single line (Chromium: a container of two 26px items in a 100px
/// height is 26px wide at min-content and 52px at max-content). The container
/// is measured with its height and its width limits left open, and the caller
/// clamps the width by the limits. A container whose width, or the width of an
/// item, follows its height (see [`width_follows_container_height`]) keeps the
/// sum of its lines, which is measured with the height.
pub(super) fn wrapping_column_min_content_width(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: &LayoutInput,
) -> Option<f32> {
    let idx = usize::from(node_id);
    if inputs.run_mode != RunMode::ComputeSize
        || inputs.axis == RequestedAxis::Vertical
        || !matches!(inputs.available_space.width, AvailableSpace::MinContent)
        || inputs.known_dimensions.width.is_some()
        || tree.context.content_limit_probes.contains(&idx)
        || !is_wrapping_column_flex(tree, idx)
    {
        return None;
    }
    // A length is the width of the box whatever its items ask for, and
    // `max-content` is the sum of the lines; the other widths (`auto`, a
    // percentage, `fit-content`, `stretch`, `min-content`) take the widest
    // item into account.
    if matches!(
        tree.physical_style(idx).size().width.expand(),
        ExpandedDimension::Length(_) | ExpandedDimension::Calc(_) | ExpandedDimension::MaxContent
    ) || width_follows_container_height(tree, node_id)
    {
        return None;
    }
    let mut along = *inputs;
    along.axis = RequestedAxis::Horizontal;
    along.known_dimensions.height = None;
    along.known_dimensions_are_definite.height = false;
    along.available_space.height = AvailableSpace::MaxContent;
    let key = MeasureKey::new(tree, idx, true, &along, Bounds::default(), None);
    use LengthProperty::*;
    Some(probe(
        tree,
        node_id,
        key,
        along,
        neutral_size_overrides(&[Width, MinWidth, MaxWidth, Height, MinHeight, MaxHeight]),
    ))
}

/// Whether the width of the flex container `node_id` or of one of its items
/// can follow the height of the container: the container has a ratio, or an
/// item takes a percentage of the height (or all of it), as a box with a ratio
/// and a percentage height does.
///
/// [`wrapping_column_min_content_width`] leaves the height of the container
/// open, so such a width would be measured without what it follows. An item
/// that grows to the height does not count: Chromium leaves the grown height
/// out of the min-content contribution of the item as well.
fn width_follows_container_height(tree: &LayoutSession<'_>, node_id: NodeId) -> bool {
    let takes_height = |idx: usize| {
        let style = tree.physical_style(idx);
        matches!(
            style.size().height.expand(),
            ExpandedDimension::Percent(_)
                | ExpandedDimension::Calc(_)
                | ExpandedDimension::FitContentPercent(_)
                | ExpandedDimension::FitContentCalc(_)
                | ExpandedDimension::Stretch
        ) || [style.min_size().height, style.max_size().height]
            .into_iter()
            .any(|limit| {
                matches!(
                    limit.expand(),
                    ExpandedLengthPercentageAuto::Percent(_)
                        | ExpandedLengthPercentageAuto::Calc(_)
                )
            })
    };
    tree.physical_style(usize::from(node_id))
        .stated_aspect_ratio()
        .is_some()
        || tree
            .child_ids(node_id)
            .any(|item| takes_height(usize::from(item)))
}

/// The border-box widths the keyword `min-width` and `max-width` of `node_id`
/// stand for in the room `inputs` offers it.
fn replaced_keyword_bounds(
    tree: &LayoutSession<'_>,
    idx: usize,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> (Bounds, Bounds) {
    let (mut width, mut height) = intrinsic_replaced_bounds(tree, idx, limits, inputs);
    // `stretch` fills the room the same way for a replaced box; it takes no
    // part in the ratio the intrinsic keywords are carried across, which the
    // layout of the box does with the length it gets.
    if is_replaced_content(tree, idx) {
        let (min, max) = (limits.min.width, limits.max.width);
        if is_stretch(min) || is_stretch(max) {
            let stretch = stretch_width(tree, idx, inputs);
            if is_stretch(min) {
                width.min = stretch;
            }
            if is_stretch(max) {
                width.max = stretch;
            }
        }
        let stretch = stretch_limit_height(tree, idx, inputs);
        if is_stretch(limits.min.height) {
            height.min = stretch;
        }
        if is_stretch(limits.max.height) {
            height.max = stretch;
        }
    }
    (width, height)
}

/// The border-box bounds the intrinsic keywords among the `min-*` and `max-*`
/// sizes of a replaced box stand for.
fn intrinsic_replaced_bounds(
    tree: &LayoutSession<'_>,
    idx: usize,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> (Bounds, Bounds) {
    if !is_replaced_content(tree, idx) {
        return (Bounds::default(), Bounds::default());
    }
    let Some(natural) = super::leaf_intrinsic_size(&tree.nodes[idx]) else {
        return (Bounds::default(), Bounds::default());
    };
    let mut style = super::block_flow::style_input::physical(tree, idx);
    if style.aspect_ratio.is_none() {
        super::apply_local_sizing(
            &mut style,
            &[OwnedPropertyOverride::aspect_ratio(
                tree.nodes[idx].keyword_aspect_ratio,
            )],
        );
    }
    // A `stretch` height whose room is definite is a stated height, which the
    // ratio carries across to the width the keywords stand for.
    if matches!(style.size.height.expand(), ExpandedDimension::Stretch)
        && let Some(room) = stretch_fit_height(tree, idx, inputs)
    {
        let adjustment =
            box_sizing_height_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
        super::apply_local_sizing(
            &mut style,
            &[OwnedPropertyOverride::length(
                LengthProperty::Height,
                raikiri_style::ComputedLengthPercentageOrAuto::Px((room - adjustment).max(0.0)),
                true,
            )
            .expect("resolved pixel height")],
        );
    }
    let content_box_ratio = tree.nodes[idx].ratio_in_content_box;
    let Some(bounds) =
        super::replaced_size::keyword_bounds(&style, inputs, natural, *limits, content_box_ratio)
    else {
        return (Bounds::default(), Bounds::default());
    };
    (
        Bounds {
            min: bounds.width.min,
            max: bounds.width.max,
        },
        Bounds {
            min: bounds.height.min,
            max: bounds.height.max,
        },
    )
}

fn resolved_width_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> Bounds {
    let idx = usize::from(node_id);
    if is_replaced_content(tree, idx) {
        return replaced_keyword_bounds(tree, idx, limits, inputs).0;
    }
    if resolves_on_vertical_axes(tree, idx) {
        return vertical_width_bounds(tree, node_id, limits, inputs);
    }
    width_bounds(tree, node_id, limits, inputs)
}

/// [`vertical_block_bounds`] at the inline size the keyword height limits of
/// the vertical box `node_id` leave it, for a parent or a positioning pass
/// that settles the width of the box before the box lays itself out.
fn vertical_width_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> Bounds {
    let idx = usize::from(node_id);
    let height = vertical_inline_bounds(tree, node_id, limits, inputs, None);
    let adjustment =
        box_sizing_height_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
    with_size_overrides(tree, idx, height.overrides(false, adjustment), |tree| {
        let mut inputs = *inputs;
        inputs.known_dimensions.height = inputs
            .known_dimensions
            .height
            .map(|known| height.apply(known));
        vertical_block_bounds(tree, node_id, limits, &inputs)
    })
}

fn resolved_height_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
    width: Bounds,
) -> Bounds {
    let idx = usize::from(node_id);
    if is_replaced_content(tree, idx) {
        return replaced_keyword_bounds(tree, idx, limits, inputs).1;
    }
    if resolves_on_vertical_axes(tree, idx) {
        return vertical_inline_bounds(tree, node_id, limits, inputs, None);
    }
    height_bounds(tree, node_id, limits, inputs, width)
}

fn width_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
) -> Bounds {
    let idx = usize::from(node_id);
    let flex_grid_container = is_flex_grid_container(tree, idx);
    // Each width is measured only when a keyword asks for it: a `min-content`
    // limit alone does not lay the box out at its max-content width too.
    let measure = |tree: &mut LayoutSession<'_>, space| {
        let along = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size::NONE,
            known_dimensions_are_definite: Size {
                width: false,
                height: false,
            },
            parent_size: inputs.parent_size,
            available_space: Size {
                width: space,
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let key = MeasureKey::new(tree, idx, true, &along, Bounds::default(), None);
        use LengthProperty::*;
        let properties: &[LengthProperty] = if flex_grid_container {
            &[Width, Height, MinWidth, MinHeight, MaxWidth, MaxHeight]
        } else {
            &[Width, MinWidth, MaxWidth]
        };
        probe(
            tree,
            node_id,
            key,
            along,
            neutral_size_overrides(properties),
        )
    };
    let mut resolved = [None, None];
    for (slot, keyword) in resolved
        .iter_mut()
        .zip([limits.min.width, limits.max.width])
    {
        let expanded = keyword.expand();
        if matches!(expanded, ExpandedDimension::Stretch) {
            *slot = stretch_width(tree, idx, inputs);
            continue;
        }
        if !matches!(
            expanded,
            ExpandedDimension::MinContent
                | ExpandedDimension::MaxContent
                | ExpandedDimension::FitContent
                | ExpandedDimension::FitContentPx(_)
                | ExpandedDimension::FitContentPercent(_)
                | ExpandedDimension::FitContentCalc(_)
        ) {
            continue;
        }
        match expanded {
            ExpandedDimension::MinContent => {
                *slot = Some(measure(tree, AvailableSpace::MinContent));
                continue;
            }
            ExpandedDimension::MaxContent => {
                *slot = Some(measure(tree, AvailableSpace::MaxContent));
                continue;
            }
            _ => {}
        }
        let min_content = measure(tree, AvailableSpace::MinContent);
        let max_content = measure(tree, AvailableSpace::MaxContent);
        let fit = |room: f32| max_content.min(room).max(min_content);
        // The limit of `fit-content(<length-percentage>)` stands in for the
        // room the parent offers; one that cannot resolve leaves the box
        // sized by the room, as `fit-content` is.
        let limit = fit_content_room(tree, idx, expanded, inputs.parent_size.width, true);
        *slot = Some(match limit {
            Some(limit) => fit(limit),
            None => match inputs.available_space.width {
                AvailableSpace::MinContent => min_content,
                AvailableSpace::MaxContent => max_content,
                AvailableSpace::Definite(room) => fit(stretch_fit_width(tree, idx, inputs, room)),
            },
        });
    }
    Bounds {
        min: resolved[0],
        max: resolved[1],
    }
}

/// The border-box heights the keyword `min-height` and `max-height` of
/// `node_id` stand for: along the block axis every intrinsic keyword is the
/// automatic height of the box at the width `inputs` give it, within the
/// `width` bounds already installed in its style (CSS Sizing 3 §5.1), and
/// `stretch` is the definite height of the containing block less the margins
/// the box takes off it.
fn height_bounds(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    limits: &ContentLimits,
    inputs: &LayoutInput,
    width: Bounds,
) -> Bounds {
    let idx = usize::from(node_id);
    let stretch = stretch_limit_height(tree, idx, inputs);
    if let Some(extent) = wrapped_column_extent(tree, idx, inputs) {
        let bound = |size: Dimension| {
            if is_stretch(size) {
                stretch
            } else {
                (!size.is_auto()).then_some(extent)
            }
        };
        return Bounds {
            min: bound(limits.min.height),
            max: bound(limits.max.height),
        };
    }
    // A flex container whose main axis is horizontal, or a grid container
    // against a keyword maximum, keeps a stated height, as along the block
    // axis of a vertical box (see `vertical_block_bounds`).
    let keyword = |size: Dimension| !size.is_auto() && !is_stretch(size);
    let (line, keeps_maximum) = definite_size_limits(
        tree,
        idx,
        true,
        inputs,
        [keyword(limits.min.height), keyword(limits.max.height)],
    );
    let keeps_maximum = keeps_maximum || fills_columns_down_its_line(tree, idx, inputs);
    let measured = (keyword(limits.min.height) && line.is_none()
        || keyword(limits.max.height) && !keeps_maximum)
        .then(|| {
            multicol_column_extent(tree, node_id, inputs, width)
                .unwrap_or_else(|| automatic_height(tree, node_id, inputs, width))
        });
    let bound = |size: Dimension, maximum: bool| {
        if is_stretch(size) {
            stretch
        } else if size.is_auto() || maximum && keeps_maximum {
            None
        } else if maximum {
            measured
        } else {
            line.or(measured)
        }
    };
    Bounds {
        min: bound(limits.min.height, false),
        max: bound(limits.max.height, true),
    }
}

/// The border-box height of the multicol container `idx` when it does not
/// follow its content: one its parent or its insets give it, or else its own
/// stated height, within its length minimum and maximum.
fn multicol_height(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> Option<f32> {
    let adjustment =
        box_sizing_height_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
    let style = tree.physical_style(idx);
    let length = |size: Dimension| {
        size.maybe_resolve(inputs.parent_size.height)
            .map(|height| height + adjustment)
    };
    inputs
        .known_dimensions
        .height
        .filter(|_| inputs.known_dimensions_are_definite.height)
        .or_else(|| length(style.size().height))
        .map(|height| {
            let height =
                length(style.max_size().height.into()).map_or(height, |max| height.min(max));
            length(style.min_size().height.into()).map_or(height, |min| height.max(min))
        })
}

/// Whether the multicol container `idx` is a flex or grid item whose columns
/// fill sequentially down a height its line or area gives it. Browsers take
/// that height as the length of its columns, and so a keyword maximum leaves
/// the container at it.
fn fills_columns_down_its_line(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> bool {
    tree.nodes
        .multicol_style(idx)
        .is_some_and(|multicol| multicol.column_fill == ColumnFillValue::Auto)
        && is_flex_grid_item(tree, idx)
        && multicol_height(tree, idx, inputs).is_none()
}

/// The border-box block size that the intrinsic keywords of the multicol
/// container `node_id` stand for: the block size of its columns, as browsers
/// measure the keywords at the height the container has. Without a stated
/// height that is the height of its balanced columns. Columns that fill
/// sequentially down a stated height are as long as that height, and
/// balanced ones as long as their content, up to that height: so
/// `height: 200px; max-height: min-content` keeps balanced columns of 50px at
/// 50px, and `height: 10px; min-height: min-content` keeps 10px. `None` for
/// any other box.
fn multicol_column_extent(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: &LayoutInput,
    width: Bounds,
) -> Option<f32> {
    let idx = usize::from(node_id);
    let multicol = tree.nodes.multicol_style(idx)?;
    let stated = multicol_height(tree, idx, inputs);
    if multicol.column_fill == ColumnFillValue::Auto
        && let Some(stated) = stated
    {
        return Some(stated);
    }
    // Only a layout balances the columns, and a measure of the block axis of
    // a container whose height follows its content lays them out (see
    // `compute_multicol_layout`): the measure takes the container as one.
    let mut along = *inputs;
    along.run_mode = RunMode::ComputeSize;
    along.axis = RequestedAxis::Vertical;
    along.known_dimensions.height = None;
    along.known_dimensions_are_definite.height = false;
    along.vertical_margins_are_collapsible = Line::FALSE;
    let key = MeasureKey::new(tree, idx, false, &along, width, None);
    use LengthProperty::*;
    let neutral = neutral_size_overrides(&[Height, MinHeight, MaxHeight]);
    let set_definite = |tree: &mut LayoutSession<'_>, definite: bool| {
        if let Some(mut style) = tree.nodes.multicol_style(idx) {
            style.height_definite = definite;
            tree.nodes.set_multicol_style(idx, Some(style));
        }
    };
    set_definite(tree, false);
    let balanced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        probe(tree, node_id, key, along, neutral)
    }));
    set_definite(tree, multicol.height_definite);
    let balanced = balanced.unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    Some(stated.map_or(balanced, |stated| balanced.min(stated)))
}

/// The border-box block size that the intrinsic keywords of the flex
/// container `idx` stand for when it wraps its items onto columns down a
/// block size that does not come from its content: the longest of the columns
/// that size makes, each as long as the outer hypothetical block sizes of its
/// items and the gaps between them, as laid out at the size `inputs`, on
/// physical axes, give it.
///
/// Browsers measure the keywords of such a container at the block size it
/// has, so a column of items broken at `height: 5px` is as tall as its
/// tallest item, and one that a stated `height: 200px` holds in one column as
/// tall as its items together. An item is counted at the size its flex basis
/// and its limits give it, before the column grows or shrinks it. A
/// container under size containment counts no item. `None` for any other box,
/// and for one with an aspect ratio, whose keywords its ratio resolves.
fn wrapped_column_extent(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    inputs: &LayoutInput,
) -> Option<f32> {
    if tree.nodes[idx].layout_display() != Display::Flex {
        return None;
    }
    // The block axis of a vertical container runs along its physical width.
    let vertical = resolves_on_vertical_axes(tree, idx);
    let style = tree.physical_style(idx);
    if style.flex_direction_is_row()
        || !style.flex_wraps()
        || style.stated_aspect_ratio().is_some()
        || !has_definite_size(tree, idx, !vertical)
    {
        return None;
    }
    let edges = (style.padding().resolve_or_zero(inputs.parent_size.width)
        + style.border().resolve_or_zero(inputs.parent_size.width))
    .sum_axes();
    let edges = if vertical { edges.width } else { edges.height };
    let containment = tree.nodes[idx].size_containment;
    if containment.width && containment.height
        || if vertical {
            containment.width
        } else {
            containment.height
        }
    {
        return Some(edges);
    }
    let items = tree
        .child_ids(NodeId::from(idx))
        .map(usize::from)
        .filter(|&child| !tree.nodes[child].is_display_none() && !is_oof_box(tree, child))
        .collect::<Vec<_>>();
    // Without growing or shrinking, each item keeps its hypothetical size in
    // the column the algorithm breaks it into. Aligned to the start of its
    // column and not offset from it, the margin box of each item starts
    // where its column does.
    let inset = |property| {
        OwnedPropertyOverride::length(
            property,
            raikiri_style::ComputedLengthPercentageOrAuto::Auto,
            false,
        )
        .expect("auto inset")
    };
    let rigid = items
        .iter()
        .map(|&item| tree.nodes.box_key(item).expect("live flex item"))
        .flat_map(|key| {
            [
                OwnedPropertyOverride::flex_grow(0.0),
                OwnedPropertyOverride::flex_shrink(0.0),
                OwnedPropertyOverride::align_self(Some(
                    raikiri_layout_style::values::AlignSelf::FLEX_START,
                )),
                inset(LengthProperty::Top),
                inset(LengthProperty::Right),
                inset(LengthProperty::Bottom),
                inset(LengthProperty::Left),
            ]
            .map(|value| (key, value))
        })
        .collect::<Vec<_>>();
    // The layouts are on the axes the algorithm runs on, those of the
    // container's own writing mode: the columns run down their height.
    let (layouts, outer) = tree.with_overrides(rigid, |tree| {
        flex_item_layouts_on_own_axes(tree, idx, *inputs, edges)
    });
    // A column is as long as its items and the gaps between them, whatever
    // space the column distributes between them or to their auto margins.
    // Aligned to the start of their column, the items of one column share
    // its start edge across the columns, on the left or on the right as the
    // cross axis runs; no item of another column has that edge.
    let mut columns: Vec<((f32, f32), f32, usize)> = Vec::new();
    for ((_, layout), (_, before_auto, after_auto)) in layouts
        .iter()
        .zip(&outer.margins)
        .filter(|((child, _), _)| items.contains(child))
    {
        let across = (
            layout.location.x - layout.margin.left,
            layout.location.x + layout.size.width + layout.margin.right,
        );
        let length = layout.size.height
            + if *before_auto { 0.0 } else { layout.margin.top }
            + if *after_auto {
                0.0
            } else {
                layout.margin.bottom
            };
        match columns.iter_mut().find(|(reach, _, _)| {
            (reach.0 - across.0).abs() < 0.01 || (reach.1 - across.1).abs() < 0.01
        }) {
            Some((reach, total, count)) => {
                *reach = (reach.0.min(across.0), reach.1.max(across.1));
                *total += length;
                *count += 1;
            }
            None => columns.push((across, length, 1)),
        }
    }
    let longest = columns
        .iter()
        .map(|&(_, length, count)| length + outer.gap * (count - 1) as f32)
        .fold(0.0_f32, f32::max);
    Some(longest + edges)
}

/// The main-axis facts of a flex container's items that its item layouts do
/// not keep: the gap between items along a column, and for each item whether
/// its margin before and after it along the column is `auto`.
struct ColumnFacts {
    gap: f32,
    margins: Vec<(usize, bool, bool)>,
}

/// The layouts the flex algorithm gives the items of the flex container
/// `idx`, run on the axes of its own writing mode as its layout runs, for
/// `inputs` on physical axes, with the facts along its columns read on the
/// same axes. `edges` is its padding and border along its columns. The
/// layouts are on the algorithm's axes.
fn flex_item_layouts_on_own_axes(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    inputs: LayoutInput,
    edges: f32,
) -> (
    Vec<(usize, raikiri_layout_geometry::BoxLayout)>,
    ColumnFacts,
) {
    use crate::layout::taffy_adapter::algorithms::flex_item_layouts;
    let run = |tree: &mut LayoutSession<'_>, node_id: NodeId, inputs: LayoutInput| {
        let layouts = flex_item_layouts(tree, node_id, inputs);
        let room = inputs
            .known_dimensions
            .height
            .map(|size| (size - edges).max(0.0));
        let gap = tree
            .query_style(idx, ReadRole::FlexContainer)
            .gap()
            .height
            .resolve_or_zero(room);
        let margins = layouts
            .iter()
            .map(|&(child, _)| {
                let margin = tree.query_style(child, ReadRole::FlexItem).margin();
                (child, margin.top.is_auto(), margin.bottom.is_auto())
            })
            .collect();
        (layouts, ColumnFacts { gap, margins })
    };
    if !resolves_on_vertical_axes(tree, idx) {
        return run(tree, NodeId::from(idx), inputs);
    }
    let mut result = None;
    tree.compute_on_own_axes(NodeId::from(idx), inputs, |tree, node_id, inputs| {
        result = Some(run(tree, node_id, inputs));
        LayoutOutput::HIDDEN
    });
    result.expect("the algorithm runs on its own axes")
}

/// The automatic border-box height of `node_id` at the width `inputs` give it,
/// within the `width` bounds already installed in its style.
fn automatic_height(
    tree: &mut LayoutSession<'_>,
    node_id: NodeId,
    inputs: &LayoutInput,
    width: Bounds,
) -> f32 {
    let idx = usize::from(node_id);
    let flex_grid_container = is_flex_grid_container(tree, idx);
    let width_adjustment =
        box_sizing_adjustment(tree, idx, inputs.parent_size.width.unwrap_or(0.0));
    let mut along = *inputs;
    along.run_mode = RunMode::ComputeSize;
    along.axis = RequestedAxis::Both;
    along.known_dimensions.height = None;
    along.known_dimensions_are_definite.height = false;
    along.vertical_margins_are_collapsible = Line::FALSE;
    let percentage_height_basis = (is_oof_box(tree, idx)
        || is_flex_grid_container(tree, idx)
        || is_flex_grid_item(tree, idx))
    .then(|| content_percentage_height_basis(tree, idx, inputs))
    .flatten();
    let key = MeasureKey::new(tree, idx, false, &along, width, percentage_height_basis);
    if let Some(height) = percentage_height_basis {
        tree.context
            .content_limit_percentage_height_bases
            .push((idx, height));
    }
    use LengthProperty::*;
    let properties: &[LengthProperty] = if flex_grid_container {
        &[Height, MinWidth, MinHeight, MaxWidth, MaxHeight]
    } else {
        &[Height, MinHeight, MaxHeight]
    };
    let mut entries = neutral_size_overrides(properties);
    // The intrinsic heights an authored `min-height` or `max-height` keyword
    // of a box with a ratio stands for are the height the ratio gives its
    // width (CSS Sizing 4 §5.1), whatever its content holds, so the
    // content-based minimum of an `auto` minimum height leaves them alone. A
    // ratio that a stated height leaves nothing to do still gives them once
    // that height is set aside. The automatic minimum of a flex item, measured
    // here too, keeps the height of its content. Replaced content resolves
    // its keywords with its natural ratio apart from this.
    let own = tree.nodes[idx].content_limits();
    let authored = |size: Dimension| !size.is_auto() && !is_stretch(size);
    let style = tree.physical_style(idx);
    if (authored(own.min.height) || authored(own.max.height))
        && !is_replaced_content(tree, idx)
        && let Some(ratio) = style.stated_aspect_ratio()
    {
        if style.block_aspect_ratio().is_none() {
            entries.push(OwnedPropertyOverride::aspect_ratio(Some(ratio)));
        }
        entries.push(zero_length(MinHeight));
    }
    if flex_grid_container {
        entries.extend(width.overrides(true, width_adjustment));
    }
    let room = repetition_room(
        tree,
        idx,
        true,
        inputs.parent_size.height,
        inputs.parent_size.width,
    )
    .map(|(entry, room)| {
        entries.push(entry);
        room
    });
    let height = probe(tree, node_id, key, along, entries);
    let height = past_repetition_room(tree, idx, true, inputs, height, room);
    if percentage_height_basis.is_some() {
        tree.context.content_limit_percentage_height_bases.pop();
    }
    height
}

/// The content-box height the measured box's authored size or its caller's
/// definite size offers to percentage-sized children during intrinsic sizing.
fn content_percentage_height_basis(
    tree: &LayoutSession<'_>,
    idx: usize,
    inputs: &LayoutInput,
) -> Option<f32> {
    let style = tree.physical_style(idx);
    let parent_width = inputs.parent_size.width.unwrap_or(0.0);
    let edges = (style.padding().resolve_or_zero(Some(parent_width))
        + style.border().resolve_or_zero(Some(parent_width)))
    .sum_axes()
    .height;
    if let Some(height) = inputs.known_dimensions.height {
        return Some((height - edges).max(0.0));
    }

    let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
        edges
    } else {
        0.0
    };
    let preferred = style
        .size()
        .height
        .maybe_resolve(inputs.parent_size.height)?
        + box_sizing_adjustment;
    let minimum = style
        .min_size()
        .height
        .maybe_resolve(inputs.parent_size.height)
        .map(|height| height + box_sizing_adjustment)
        .unwrap_or(0.0);
    Some((preferred.max(minimum) - edges).max(0.0))
}

/// The border-box width the box `idx` stretches to in the width `inputs`
/// offer it, which an intrinsic sizing pass leaves open (see
/// [`stretch_fit_width`]).
fn stretch_width(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> Option<f32> {
    if let Some(line) = flex_line_room(tree, idx, true) {
        return Some(stretch_in_flex_line(
            tree,
            idx,
            inputs.parent_size.width,
            line,
            true,
        ));
    }
    match inputs.available_space.width {
        AvailableSpace::Definite(room) => Some(stretch_fit_width(tree, idx, inputs, room)),
        AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
    }
}

/// The border-box width the box `idx` would stretch to in the room `inputs`
/// offers it: the width of its containing block less its margins, an `auto`
/// margin counting for nothing, and no more than the `room` the parent leaves
/// it (CSS Sizing 3 §3.1.1). Without a containing block width, that room.
pub(in crate::layout) fn stretch_fit_width(
    tree: &LayoutSession<'_>,
    idx: usize,
    inputs: &LayoutInput,
    room: f32,
) -> f32 {
    let Some(basis) = inputs.parent_size.width else {
        return room.max(0.0);
    };
    (basis - stretch_margins(tree, idx, Some(basis), true))
        .min(room)
        .max(0.0)
}

/// The margins of the box `idx` that a `stretch` size along the physical
/// `width` (or height) leaves out of its room: a percentage margin resolves
/// against the containing block `width`, and an `auto` margin counts for
/// nothing.
fn stretch_margins(
    tree: &LayoutSession<'_>,
    idx: usize,
    containing_width: Option<f32>,
    width: bool,
) -> f32 {
    let margin = tree.physical_style(idx).margin();
    let side = |side: LengthPercentageAuto| side.resolve(containing_width).unwrap_or(0.0);
    if width {
        side(margin.left) + side(margin.right)
    } else {
        side(margin.top) + side(margin.bottom)
    }
}

/// The border-box height the box `idx` would stretch to in the room `inputs`
/// offers it: the definite height of its containing block less the margins it
/// takes off it (CSS Sizing 4 §5.1). A box that is not a block child keeps all
/// its margins out of the room; a block child keeps those its parent holds in
/// (see [`HeldMargins`]). Without a definite height the keyword has no effect.
/// An out-of-flow box stretches to the room between its insets instead.
/// Shared with table sizing before the grid's height limits are applied.
pub(in crate::layout) fn stretch_fit_height(
    tree: &LayoutSession<'_>,
    idx: usize,
    inputs: &LayoutInput,
) -> Option<f32> {
    // The room of an out-of-flow box is what its containing block leaves it
    // between its insets and margins, which is the space it is offered.
    if is_oof_box(tree, idx) {
        return match inputs.available_space.height {
            AvailableSpace::Definite(room) => Some(room.max(0.0)),
            AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
        };
    }
    let room = inputs.parent_size.height?;
    let margin = tree.physical_style(idx).margin();
    let side = |side: LengthPercentageAuto| side.resolve(inputs.parent_size.width).unwrap_or(0.0);
    let held = tree
        .context
        .held_margins
        .iter()
        .rev()
        .find(|held| held.node == idx)
        .map_or(Line::TRUE, |held| held.holds);
    let taken = if held.start { side(margin.top) } else { 0.0 }
        + if held.end { side(margin.bottom) } else { 0.0 };
    Some((room - taken).max(0.0))
}

/// The border-box height a `stretch` limit of the box `idx` stands for:
/// against the flex line it is laid out in when its container resolves it
/// there (see [`with_flex_line_item_limits`]), and as
/// [`stretch_fit_height`] has it otherwise.
fn stretch_limit_height(tree: &LayoutSession<'_>, idx: usize, inputs: &LayoutInput) -> Option<f32> {
    match flex_line_room(tree, idx, false) {
        Some(line) => Some(stretch_in_flex_line(
            tree,
            idx,
            inputs.parent_size.width,
            line,
            false,
        )),
        None => stretch_fit_height(tree, idx, inputs),
    }
}

/// The cross size of the flex line the item `idx` is laid out in, when its
/// container resolves the `stretch` limits of the item along the physical
/// `width` (or height) against that line (see [`with_flex_line_item_limits`]).
fn flex_line_room(tree: &LayoutSession<'_>, idx: usize, width: bool) -> Option<f32> {
    tree.context
        .flex_line_stretch_rooms
        .get(&idx)
        .filter(|(along_width, _)| *along_width == width)
        .map(|&(_, line)| line)
}

/// The border-box size a flex item `idx` stretches to along the physical
/// `width` (or height) in a flex `line` of that size: the line less the
/// margins of the item, a percentage margin resolving against the
/// `container_width` and an `auto` margin counting for nothing.
fn stretch_in_flex_line(
    tree: &LayoutSession<'_>,
    idx: usize,
    container_width: Option<f32>,
    line: f32,
    width: bool,
) -> f32 {
    (line - stretch_margins(tree, idx, container_width, width)).max(0.0)
}

/// The vertical margins of a block child that its parent holds in, which a
/// `stretch` height of the child leaves out of the room, while the parent lays
/// the child out. A margin that would escape the parent takes none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeldMargins {
    node: usize,
    holds: Line<bool>,
}

impl HeldMargins {
    pub(crate) fn new(node: usize, holds: Line<bool>) -> Self {
        Self { node, holds }
    }
}

/// Whether sizing needs the parent's held-margin context for a stretch
/// height limit, or for a table's own stretch height before its grid limits.
pub(crate) fn needs_stretch_height_room(tree: &LayoutSession<'_>, child: usize) -> bool {
    let limits = tree.nodes[child].content_limits();
    is_stretch(limits.min.height)
        || is_stretch(limits.max.height)
        || (is_table_content_limits(tree, child)
            && is_stretch(tree.physical_style(child).size().height))
}

/// Whether the box `child` states a `stretch` width as a `min-width` and as a
/// `max-width`. A parent that places the box beside floats finds the room it
/// stretches to there, so it applies these itself (see [`StretchWidths::clamp`]).
pub(crate) fn stretch_widths(tree: &LayoutSession<'_>, child: usize) -> StretchWidths {
    let limits = tree.nodes[child].content_limits();
    StretchWidths {
        min: is_stretch(limits.min.width),
        max: is_stretch(limits.max.width),
    }
}

/// Which of the `min-width` and `max-width` of a box are `stretch`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StretchWidths {
    min: bool,
    max: bool,
}

impl StretchWidths {
    pub(crate) fn any(self) -> bool {
        self.min || self.max
    }

    /// `width`, a border-box width that already respects the lengths stated as
    /// `min-width` and `max-width`, within the `stretch` ones: the border-box
    /// `minimum` and `maximum` that `bounds` hold, and the room `stretch` fills.
    /// The minimum wins over the maximum.
    pub(crate) fn clamp(self, width: f32, bounds: (Option<f32>, Option<f32>), stretch: f32) -> f32 {
        let minimum = if self.min {
            Some(bounds.0.map_or(stretch, |minimum| minimum.max(stretch)))
        } else {
            bounds.0
        };
        let maximum = if self.max {
            Some(bounds.1.map_or(stretch, |maximum| maximum.min(stretch)))
        } else {
            bounds.1
        };
        let width = maximum.map_or(width, |maximum| width.min(maximum));
        minimum.map_or(width, |minimum| width.max(minimum))
    }
}

#[cfg(test)]
mod tests;
