//! Project-owned block flow using public Taffy primitives.

mod children;
pub(crate) use children::content_alignment_offset;
pub(crate) mod context;
pub(crate) mod legend;
mod positioned;
mod sizing;
pub(crate) mod style_input;

pub(crate) use children::{
    justified_offset, justified_offset_along, justify_fits_content, justify_stretches_child,
    static_inline_share, static_inline_shares, static_line_indent,
};
pub(crate) use positioned::aligned_static_position;

use crate::layout::context::{LayoutSession, TextGroupScope};
use crate::layout::dispatch::measure_against_parent_height;
use crate::layout::protocol::{
    AvailableSpace, CollapsibleMarginSet, FloatDirection, FloatIntrinsicWidthCalculator,
    LayoutInput, LayoutOutput, NodeId, RequestedAxis, RunMode, SizingMode,
};
use context::{BlockContext, BlockFormattingContext};
use raikiri_layout_geometry::MaybeMath;
use raikiri_layout_geometry::{BoxLayout, Edges, Line, Point, Size};
use raikiri_layout_style::BoxStyle as Style;
use raikiri_layout_style::values::{
    AlignContentKeyword, BoxGenerationMode, Clear, Direction, ExpandedDimension, Float, Position,
    ResolveOrZero,
};
use shodo::style::TextGroupAlign;
pub(crate) use sizing::Metrics;

/// Whether a block child's normal flow shares its parent's float context. A
/// table, a replaced box and a form control do not: their border boxes keep
/// clear of the margin boxes of the floats in the context they sit in (CSS 2.1
/// §9.5).
/// The physical leaf metadata probe uses this same eligibility rule.
pub(super) fn shares_context(style: &Style) -> bool {
    style.is_block()
        && !style.item_is_table
        && !style.item_is_replaced
        && !style.item_avoids_floats
        && style.float == Float::None
        && style.position != Position::Absolute
        && !style.overflow.x.is_scroll_container()
        && !style.overflow.y.is_scroll_container()
        && !style.contain.establishes_independent_formatting_context()
        && style.align_content.keyword == AlignContentKeyword::Normal
}

/// Whether the block `child` of `parent`, whose style is `style`, shares the
/// float context of `parent`. A box with another writing mode than its
/// container's roots a context of its own, even when it flows in the
/// container's block direction, as `sideways-lr` does in a `vertical-lr`
/// container (CSS Writing Modes 4 §3.1).
fn shares_parent_context(
    tree: &LayoutSession<'_>,
    parent: NodeId,
    child: NodeId,
    style: &Style,
) -> bool {
    use crate::layout::dispatch::used_writing_mode;
    shares_context(style)
        && used_writing_mode(tree, usize::from(parent))
            == used_writing_mode(tree, usize::from(child))
}

/// Whether the in-flow block `child` of `parent` shares the float context of
/// `parent`, so that its lines flow beside the floats before it.
pub(crate) fn child_shares_parent_context(
    tree: &LayoutSession<'_>,
    parent: NodeId,
    child: NodeId,
) -> bool {
    shares_parent_context(tree, parent, child, &child_style(tree, child))
}

/// The border-box width block flow gives the block-level `child` laid out
/// with `inputs` where its `auto` width would be `width`: held to its minimum
/// and maximum width, to those its aspect ratio carries across from its
/// height, and to its padding and borders.
pub(crate) fn clamp_child_width(
    tree: &LayoutSession<'_>,
    child: NodeId,
    inputs: LayoutInput,
    width: f32,
) -> f32 {
    let node = &tree.nodes[usize::from(child)];
    sizing::Metrics::resolve(
        &child_style(tree, child),
        node.svg_width_follows_available,
        node.ratio_in_content_box,
        inputs,
    )
    .clamp_width(width)
}

fn child_style(tree: &LayoutSession<'_>, child: NodeId) -> Style {
    style_input::child(tree, usize::from(child))
}

fn child_inputs(parent: Size<Option<f32>>, width: Option<f32>, run_mode: RunMode) -> LayoutInput {
    LayoutInput {
        run_mode,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width,
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: true,
        },
        parent_size: parent,
        available_space: Size {
            width: width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    }
}

/// Whether a spanner lies below `node` in blocks that share its formatting
/// context, so that it spans the columns of the multicol container around
/// `node` all the same.
fn contains_spanner(tree: &LayoutSession<'_>, node: NodeId) -> bool {
    tree.child_ids(node).any(|child| {
        let style = child_style(tree, child);
        // A spanner roots a formatting context of its own, but still spans
        // the columns of the container whose context it sits in.
        crate::layout::is_spanner(tree, usize::from(child))
            || (shares_parent_context(tree, node, child, &style) && contains_spanner(tree, child))
    })
}

/// The width of the margin box of `child` under `space`, measured as a whole.
///
/// The box is measured with the margin collapsing its layout runs in, so that
/// measuring it does not empty the cache of the sizes it is laid out with.
fn outer_width(
    tree: &mut LayoutSession<'_>,
    parent: NodeId,
    child: NodeId,
    margin: f32,
    space: AvailableSpace,
    percent_height: Option<f32>,
) -> f32 {
    let parent_size = Size {
        width: None,
        height: percent_height,
    };
    let mut inputs = child_inputs(parent_size, None, RunMode::ComputeSize);
    inputs.available_space.width = space;
    // Only the width is read, so only the width is asked for: a child that
    // can tell its width without laying its content out does so.
    inputs.axis = RequestedAxis::Horizontal;
    let mut style = child_style(tree, child);
    let margins_collapse = shares_parent_context(tree, parent, child, &style);
    inputs.vertical_margins_are_collapsible = Line {
        start: margins_collapse,
        end: margins_collapse,
    };
    // A child that states `height: stretch` fills the definite height of the
    // parent's content box, as it does once it is laid out, and an `auto`
    // width follows from that height through the aspect ratio of the box. Its
    // vertical margins are taken as held inside the parent.
    if let Some(height) =
        percent_height.filter(|_| matches!(style.size.height.expand(), ExpandedDimension::Stretch))
    {
        let edges = style
            .margin
            .map(|edge| edge.resolve(Some(0.0)).unwrap_or(0.0));
        let room = (height - edges.top - edges.bottom).max(0.0);
        crate::layout::dispatch::content_limits::resolve_stretch_height_limits_in_style(
            tree,
            child,
            &mut style,
            Some(room),
            0.0,
        );
        inputs.known_dimensions.height = Some(room);
        let metrics = Metrics::resolve(
            &style,
            tree.nodes[usize::from(child)].svg_width_follows_available,
            tree.nodes[usize::from(child)].ratio_in_content_box,
            inputs,
        );
        inputs.known_dimensions.height = Some(metrics.clamp_height(room));
    }
    let measured =
        measure_against_parent_height(tree, usize::from(child), percent_height, |tree| {
            tree.compute_child_layout_with_block_ctx(child, inputs, None)
        });
    measured.size.width + margin
}

/// The width of the content of `node` under `space`, as `(columns, spanners)`:
/// of what flows in the columns of a multicol container, and of what spans
/// them. Any other container has no spanners. `multicol` tells that `node` is
/// a multicol container or a block below one that shares its columns.
/// `percent_height` is the definite height of its content box, against which
/// a child's percentage height resolves while the child's width is measured.
fn intrinsic_widths(
    tree: &mut LayoutSession<'_>,
    node: NodeId,
    multicol: bool,
    space: AvailableSpace,
    percent_height: Option<f32>,
) -> (f32, f32) {
    let children: Vec<_> = tree.child_ids(node).collect();
    let mut width = 0.0_f32;
    let mut spanning = 0.0_f32;
    // A min-content measure takes the floats from the library; a max-content
    // one counts them beside the boxes that follow them.
    let mut floats = FloatIntrinsicWidthCalculator::new(space);
    let mut beside = FloatsBeside::default();
    for child in children {
        let style = child_style(tree, child);
        if style.box_generation_mode() == BoxGenerationMode::None
            || style.position == Position::Absolute
        {
            continue;
        }
        let margin = style
            .margin
            .map(|edge| edge.resolve(Some(0.0)).unwrap_or(0.0));
        let spans = multicol && style.float == Float::None;
        if spans
            && shares_parent_context(tree, node, child, &style)
            && !crate::layout::is_spanner(tree, usize::from(child))
            && contains_spanner(tree, child)
        {
            // The box holds both columns and spanners; its own edges are
            // around each of them. A width of its own fixes what it adds to
            // the columns, and leaves the spanners below it as they are.
            let edges = margin.horizontal_axis_sum()
                + style.padding.resolve_or_zero(None).horizontal_axis_sum()
                + style.border.resolve_or_zero(None).horizontal_axis_sum();
            let (inner, spanners) = intrinsic_widths(tree, child, true, space, percent_height);
            let columns = if style.size.width.is_auto() {
                inner + edges
            } else {
                outer_width(
                    tree,
                    node,
                    child,
                    margin.horizontal_axis_sum(),
                    space,
                    percent_height,
                )
            };
            width = width.max(columns);
            beside.end_run();
            spanning = spanning.max(spanners + edges);
            continue;
        }
        let child_width = outer_width(
            tree,
            node,
            child,
            margin.horizontal_axis_sum(),
            space,
            percent_height,
        );
        match style.float {
            Float::Left | Float::Right => {
                let direction = if style.float == Float::Left {
                    FloatDirection::Left
                } else {
                    FloatDirection::Right
                };
                if space == AvailableSpace::MaxContent {
                    beside.add_float(child_width, direction, style.clear);
                } else {
                    floats.add_float(child_width, direction, style.clear);
                }
            }
            // A spanner leaves the run of floats in the columns open, as
            // browsers measure it.
            Float::None if spans && crate::layout::is_spanner(tree, usize::from(child)) => {
                spanning = spanning.max(child_width);
            }
            Float::None
                if space == AvailableSpace::MaxContent
                    && !shares_parent_context(tree, node, child, &style) =>
            {
                beside.clear(style.clear);
                let border_box = child_width - margin.left - margin.right;
                width = width.max(beside.contribution(border_box, margin.left, margin.right));
                beside.end_run();
            }
            Float::None => {
                width = width.max(child_width);
                beside.end_run();
            }
        }
    }
    (width.max(floats.result()).max(beside.widest()), spanning)
}

/// The floats of a max-content measure, in runs: the margin boxes of the
/// floats on each side since the last in-flow child.
///
/// Browsers count floats side by side only up to the next in-flow child,
/// which ends the run. A box that makes its own context (a table,
/// `flow-root`, a scroller, a replaced box) sits beside the floats of the run,
/// so its contribution adds their widths. A positive margin on a side is room
/// the floats already take, and a negative one pulls the box over them.
#[derive(Default)]
struct FloatsBeside {
    /// The summed widths of the floats on the left and on the right.
    sides: [f32; 2],
    /// The widest that the floats of a run came to side by side.
    widest: f32,
}

impl FloatsBeside {
    fn add_float(&mut self, width: f32, direction: FloatDirection, clear: Clear) {
        self.clear(clear);
        self.sides[direction as usize] += width;
    }

    /// Places the next box below the floats on the sides that `clear` names.
    fn clear(&mut self, clear: Clear) {
        self.widest = self.widest.max(self.sides[0] + self.sides[1]);
        if matches!(clear, Clear::Left | Clear::Both) {
            self.sides[0] = 0.0;
        }
        if matches!(clear, Clear::Right | Clear::Both) {
            self.sides[1] = 0.0;
        }
    }

    /// The width that a box with `border_box` and the side margins `left` and
    /// `right` takes beside the floats.
    fn contribution(&self, border_box: f32, left: f32, right: f32) -> f32 {
        let side = |floats: f32, margin: f32| {
            if margin > 0.0 {
                floats.max(margin)
            } else {
                floats + margin
            }
        };
        border_box + side(self.sides[0], left) + side(self.sides[1], right)
    }

    /// Ends the run at an in-flow child.
    fn end_run(&mut self) {
        self.clear(Clear::Both);
    }

    /// The widest that the floats came to side by side in any run.
    fn widest(&mut self) -> f32 {
        self.end_run();
        self.widest
    }
}

/// The min-content width of the content of `node`, which a multicol container
/// counts across its columns.
fn min_content_width(
    tree: &mut LayoutSession<'_>,
    node: NodeId,
    percent_height: Option<f32>,
) -> f32 {
    let multicol = tree
        .nodes
        .multicol_style(usize::from(node))
        .filter(|style| style.horizontal);
    let (columns, spanners) = intrinsic_widths(
        tree,
        node,
        multicol.is_some(),
        AvailableSpace::MinContent,
        percent_height,
    );
    match multicol {
        Some(multicol) => {
            multicol
                .intrinsic_inline_sizes((columns, columns), (spanners, spanners))
                .0
        }
        None => columns,
    }
}

/// Whether `node` is an inline box that stays inline: a float, an absolutely
/// positioned box and an item of a flex or grid container are blockified
/// (CSS Display 3 §2.7) and are the containing block of their children.
fn is_inline_box(tree: &LayoutSession<'_>, node: NodeId, style: &Style) -> bool {
    use crate::layout::{BoxParentScope, box_tree::BoxTree};
    children::is_non_atomic_inline(tree, node)
        && style.float == Float::None
        && style.position != Position::Absolute
        && !BoxTree::for_layout(tree.document)
            .parent(usize::from(node), BoxParentScope::LayoutRoot)
            .is_some_and(|parent| tree.nodes[parent].display().is_flex_or_grid_container())
}

/// The metrics of the block `node`, as [`Metrics::resolve`] settles them for
/// `inputs`, except that a size taken from the cross size a wrapping flex
/// container stretches the box to does not carry across its aspect ratio.
///
/// A container that wraps its items onto more than one line does not take that
/// cross size as definite (CSS Flexbox 1 §9.4), so the box takes its main size
/// from its content, as it does when no cross size is given.
fn item_metrics(
    tree: &LayoutSession<'_>,
    node: NodeId,
    style: &Style,
    width_stands_in: bool,
    content_box_ratio: bool,
    inputs: LayoutInput,
) -> Metrics {
    let main_is_width = tree.flex_main_axis_is_width(usize::from(node));
    // The flex algorithm settles the main size of an item and the cross size
    // it lays the item out at, except a cross size that only hints at the
    // stretch of a wrapping line, which the item measures past.
    let hint = main_is_width.is_some()
        && tree.is_wrapping_stretch_hint(usize::from(node), style, inputs.known_dimensions);
    let settled = |main: bool| main_is_width.is_some() && (main || !hint);
    let mut metrics = Metrics::resolve_flexed(
        style,
        width_stands_in,
        content_box_ratio,
        inputs,
        Size {
            width: settled(main_is_width == Some(true)),
            height: settled(main_is_width == Some(false)),
        },
    );
    // A cyclic percentage width is auto for this grid contribution, so its
    // ratio-derived preferred width keeps the ordinary min-content floor.
    metrics.ratio_width |=
        super::grid_cyclic_ratio_content_minimum(tree, usize::from(node), style, inputs)
            && metrics.preferred.width.is_some();
    let known = inputs.known_dimensions;
    // Only a box with a ratio takes a size from the other axis, and a stretch
    // hint is the one size known while the other is not.
    if style.aspect_ratio.is_none()
        || known.width.is_some() == known.height.is_some()
        || !tree.is_wrapping_stretch_hint(usize::from(node), style, known)
    {
        return metrics;
    }
    let ignoring_hint = Metrics::resolve(
        style,
        width_stands_in,
        content_box_ratio,
        LayoutInput {
            known_dimensions: Size::NONE,
            known_dimensions_are_definite: Size {
                width: false,
                height: false,
            },
            ..inputs
        },
    );
    if known.height.is_some() {
        Metrics {
            preferred: Size {
                width: ignoring_hint.preferred.width,
                height: metrics.preferred.height,
            },
            ratio_width: ignoring_hint.ratio_width,
            ..metrics
        }
    } else {
        Metrics {
            preferred: Size {
                width: metrics.preferred.width,
                height: ignoring_hint.preferred.height,
            },
            ratio_height: ignoring_hint.ratio_height,
            ..metrics
        }
    }
}

/// Whether `inputs` ask only for the width of the block container `node`,
/// which follows from the widths of its content without laying it out.
///
/// The width of a box in a vertical writing mode is its block size, which
/// takes its lines, and a multicol container sizes its columns from the
/// height it lays them out in, so both are laid out for it. A box measured
/// for its baseline needs its lines too.
fn answers_width_alone(tree: &LayoutSession<'_>, node: NodeId, inputs: LayoutInput) -> bool {
    let idx = usize::from(node);
    inputs.run_mode == RunMode::ComputeSize
        && inputs.axis == RequestedAxis::Horizontal
        && !tree.nodes[idx].used_writing_mode.is_vertical()
        && !tree.nodes[idx].is_multicol_container()
        && tree.context.baseline_measure_owners.last() != Some(&idx)
}

pub(crate) fn compute_block_flow(
    tree: &mut LayoutSession<'_>,
    node: NodeId,
    inputs: LayoutInput,
    context: Option<&mut BlockContext<'_>>,
) -> LayoutOutput {
    let style = style_input::container(tree, usize::from(node));
    let content_box_ratio = tree.nodes[usize::from(node)].ratio_in_content_box;
    let width_stands_in = tree.nodes[usize::from(node)].svg_width_follows_available;
    // An inline laid out here as a block holds blocks of the paragraph around
    // it, whose containing block is that paragraph's content box (CSS 2.1
    // §10.1): a percentage height below the inline resolves against the
    // height the inline was given, not against its own `auto` one.
    let inline = is_inline_box(tree, node, &style);
    let in_the_block_around = |metrics: Metrics| Metrics {
        percent_height: if inline {
            inputs.parent_size.height
        } else {
            metrics.percent_height
        },
        ..metrics
    };
    let metrics = in_the_block_around(item_metrics(
        tree,
        node,
        &style,
        width_stands_in,
        content_box_ratio,
        inputs,
    ));
    let width = if let Some(width) = metrics.preferred.width {
        if metrics.ratio_width {
            let minimum = min_content_width(tree, node, metrics.percent_height)
                + metrics.inset.horizontal_axis_sum();
            // The width the content asks for is capped by the maximum the
            // box states, not by one carried over from its height, which
            // the automatic minimum overrides.
            width.max(minimum.maybe_clamp(None, metrics.own_max.width))
        } else {
            width
        }
    } else {
        let multicol = tree
            .nodes
            .multicol_style(usize::from(node))
            .filter(|style| style.horizontal);
        let (maximum_columns, maximum_spanners) = intrinsic_widths(
            tree,
            node,
            multicol.is_some(),
            AvailableSpace::MaxContent,
            metrics.percent_height,
        );
        let (minimum_columns, minimum_spanners) = intrinsic_widths(
            tree,
            node,
            multicol.is_some(),
            AvailableSpace::MinContent,
            metrics.percent_height,
        );
        // The columns of a multicol container repeat the width of its content.
        let (minimum, maximum) = match multicol {
            Some(multicol) => multicol.intrinsic_inline_sizes(
                (minimum_columns, maximum_columns),
                (minimum_spanners, maximum_spanners),
            ),
            None => (minimum_columns, maximum_columns),
        };
        let maximum = maximum + metrics.inset.horizontal_axis_sum();
        let minimum = minimum + metrics.inset.horizontal_axis_sum();
        let fit = |limit: f32| maximum.min(limit).max(minimum);
        let width = match style.size.width.expand() {
            ExpandedDimension::MinContent => minimum,
            ExpandedDimension::MaxContent => maximum,
            // `stretch` fills the room the parent offers, which is the border
            // box left after the margins (CSS Sizing 4 §5.1); without a
            // definite room it sizes like `auto`.
            ExpandedDimension::Stretch => match inputs.available_space.width {
                AvailableSpace::Definite(room) => room,
                AvailableSpace::MaxContent => maximum,
                AvailableSpace::MinContent => minimum,
            },
            // `fit-content(<length-percentage>)` takes the room its limit
            // makes, which `with_fit_content_room` offers before this runs.
            _ => match inputs.available_space.width {
                AvailableSpace::MaxContent => maximum,
                AvailableSpace::MinContent => minimum,
                AvailableSpace::Definite(limit) => fit(limit),
            },
        };
        // A width that fills the room it is offered is not the ratio's to give.
        let fills_room = matches!(style.size.width.expand(), ExpandedDimension::Stretch)
            && matches!(inputs.available_space.width, AvailableSpace::Definite(_));
        let ratio_floor = if fills_room {
            0.0
        } else {
            metrics.ratio_edge_width(&style, content_box_ratio)
        };
        metrics.clamp_width(width).max(ratio_floor)
    };
    // A width the content settled, with no height to go by, gives the height
    // through the aspect ratio.
    let metrics = if style.aspect_ratio.is_some()
        && metrics.preferred.width.is_none()
        && metrics.preferred.height.is_none()
    {
        let mut sized = inputs;
        sized.known_dimensions.width = Some(width);
        in_the_block_around(Metrics::resolve(
            &style,
            width_stands_in,
            content_box_ratio,
            sized,
        ))
    } else {
        metrics
    };
    // A probe for the width alone is answered by the width: the lines and the
    // boxes inside are laid out only for the height, which the request does
    // not ask for. A parent that sizes its children by their min-content and
    // max-content widths, a grid or a flex container, asks this of every item
    // and of the blocks inside it, and laying their content out at each of
    // those widths made the probes cost as much as laying the items out.
    // A shared block context would miss the floats and collapsed margins
    // this box records in it, so only a box laid out on its own answers early.
    if context.is_none() && answers_width_alone(tree, node, inputs) {
        return LayoutOutput::from_outer_size(Size { width, height: 0.0 });
    }
    let align = tree.nodes[usize::from(node)].text_group_align;
    let mut shared = context.filter(|_| shares_context(&style));
    let run = |tree: &mut LayoutSession<'_>, shared: Option<&mut BlockContext<'_>>| {
        if let Some(ctx) = shared {
            return layout_context(tree, node, inputs, &style, metrics, width, ctx);
        }
        let mut owner = BlockFormattingContext::new();
        layout_context(
            tree,
            node,
            inputs,
            &style,
            metrics,
            width,
            &mut owner.root_block_context(),
        )
    };
    if align == TextGroupAlign::None {
        return run(tree, shared);
    }
    if matches!(
        tree.context.text_group,
        TextGroupScope::Probing | TextGroupScope::Skipping
    ) {
        // Its lines are not part of the group being measured, so it is laid
        // out once, unpadded, with nothing below it joining anything.
        let outer = std::mem::replace(&mut tree.context.text_group, TextGroupScope::Skipping);
        let output = run(tree, shared);
        tree.context.text_group = outer;
        return output;
    }
    // The box roots a `text-group-align` group: the lines under it are laid
    // out once to find the space the shortest leaves unfilled, then again
    // with every line padded by it. The measuring pass leaves the block
    // context as it found it.
    let outer = std::mem::replace(&mut tree.context.text_group, TextGroupScope::Probing);
    tree.context.text_group_shortest = None;
    let saved = shared.as_deref().map(BlockContext::snapshot);
    run(tree, shared.as_deref_mut());
    if let (Some(ctx), Some(saved)) = (shared.as_deref_mut(), &saved) {
        ctx.restore(saved);
    }
    let padding = tree.context.text_group_shortest.take().unwrap_or(0.0);
    tree.context.text_group = TextGroupScope::Applying { align, padding };
    let output = run(tree, shared);
    tree.context.text_group = outer;
    output
}

fn layout_context(
    tree: &mut LayoutSession<'_>,
    node: NodeId,
    inputs: LayoutInput,
    style: &Style,
    metrics: Metrics,
    width: f32,
    ctx: &mut BlockContext<'_>,
) -> LayoutOutput {
    let collapse_start = shares_context(style)
        && inputs.vertical_margins_are_collapsible.start
        && metrics.inset.top == 0.0;
    let body_fill = crate::layout::quirks_fill::BodyFill::of(tree, usize::from(node)).map(|fill| {
        let ratio = fill.ratio_height(tree, width, metrics.inset.left + metrics.inset.right);
        (fill, ratio)
    });
    let adjoining_end = shares_context(style)
        && inputs.vertical_margins_are_collapsible.end
        && metrics.inset.bottom == 0.0;
    let collapse_end = adjoining_end
        && matches!(
            style.size.height.expand(),
            ExpandedDimension::Auto | ExpandedDimension::Stretch
        )
        && (metrics.preferred.height.is_none()
            // A filled body whose aspect ratio gives no more than the fill is
            // as tall as an `auto` one.
            || body_fill.is_some_and(|(fill, ratio)| !fill.ratio_exceeds_override(ratio)));
    if ctx.is_bfc_root() {
        ctx.set_width(width);
        ctx.set_origin_resolved(!collapse_start);
    }
    ctx.apply_content_box_inset([metrics.inset.left, metrics.inset.right]);
    let mut flow = children::layout(
        tree,
        node,
        inputs,
        style,
        metrics,
        width,
        ctx,
        collapse_start,
        collapse_end,
    );
    let mut natural_end = flow.end;
    if ctx.is_bfc_root() {
        natural_end = natural_end.max(ctx.floated_content_height_contribution());
    }
    let auto_height = metrics.clamp_height(natural_end + metrics.inset.bottom);
    tree.nodes[usize::from(node)].auto_block_size = Some(auto_height);
    let height = match metrics.preferred.height {
        // The content raises the height up to the maximum the box states,
        // not one carried over from its width.
        Some(height) if metrics.ratio_height => height
            .max((natural_end + metrics.inset.bottom).maybe_clamp(None, metrics.own_max.height)),
        Some(height) => height,
        None => auto_height,
    };
    // When `min-height` raises the used height above the content, or
    // `max-height` holds it below the content, the last child's bottom
    // margin no longer adjoins the bottom edge. As in browsers, it then
    // neither escapes nor adds to the height those limits fixed. The floor
    // that the padding and border set does not separate it.
    let content_height = natural_end + metrics.inset.bottom;
    let raised =
        height > content_height && metrics.min.height.is_some_and(|min| min > content_height);
    let lowered =
        height < content_height && metrics.max.height.is_some_and(|max| max < content_height);
    let height_separates = collapse_end && (raised || lowered);
    // A filled body in quirks mode fills the root element less its margins
    // as they collapse with those that adjoin its edges. The fill is only a
    // minimum, so a taller height the aspect ratio gives is kept.
    let (height, height_separates) = match body_fill {
        Some((fill, ratio)) => {
            let (height, separates) = fill.height(
                content_height,
                ratio,
                if collapse_start {
                    flow.leading
                } else {
                    CollapsibleMarginSet::ZERO
                },
                if collapse_end {
                    flow.trailing
                } else {
                    CollapsibleMarginSet::ZERO
                },
            );
            (height, collapse_end && separates)
        }
        None => (height, height_separates),
    };
    let size = Size { width, height };
    children::align(
        tree,
        style,
        &mut flow,
        height - metrics.inset.bottom - natural_end,
    );
    flow.add_legend();
    let mut overflow = flow.overflow.union(flow.float_overflow);
    if style.direction == Direction::Rtl {
        let origin = width - metrics.border.right;
        overflow = Edges {
            left: (origin - overflow.right).min(0.0),
            right: (origin - overflow.left).max(0.0),
            top: overflow.top - metrics.border.top,
            bottom: overflow.bottom - metrics.border.top,
        };
    } else {
        overflow.left -= metrics.border.left;
        overflow.right -= metrics.border.left;
        overflow.top -= metrics.border.top;
        overflow.bottom -= metrics.border.top;
    }
    overflow.left = overflow.left.min(0.0);
    overflow.top = overflow.top.min(0.0);
    overflow.right = overflow.right.max(0.0);
    overflow.bottom = overflow.bottom.max(0.0);
    if style.overflow.x.is_scroll_container() || style.overflow.y.is_scroll_container() {
        let end_padding = if style.direction == Direction::Rtl {
            metrics.padding.left
        } else {
            metrics.padding.right
        };
        overflow.right =
            (overflow.right + end_padding).max(width - metrics.border.horizontal_axis_sum());
        overflow.bottom = (overflow.bottom + metrics.padding.bottom)
            .max(height - metrics.border.vertical_axis_sum());
    }
    LayoutOutput {
        oof_candidates: flow.oof_candidates,
        oof_positioning_area: (inputs.run_mode == RunMode::PerformLayout)
            .then(|| positioned::positioning_area(metrics, size)),
        size,
        scrollable_overflow_rect: overflow,
        overflow_origin: crate::layout::protocol::OverflowOrigin::ScrollOrigin,
        baselines: flow.baselines,
        top_margin: if collapse_start {
            flow.leading
        } else {
            CollapsibleMarginSet::ZERO
        },
        bottom_margin: if collapse_end && !height_separates {
            flow.trailing
        } else {
            CollapsibleMarginSet::ZERO
        },
        // A zero used height can collapse through even when its explicit
        // height prevents the last child's margin escaping the bottom edge.
        margins_can_collapse_through: collapse_start
            && adjoining_end
            && flow.through
            && height == 0.0
            && !metrics.min.height.is_some_and(|min| min > 0.0),
    }
}

fn commit(
    tree: &mut LayoutSession<'_>,
    node: NodeId,
    order: usize,
    metrics: Metrics,
    output: &LayoutOutput,
    location: Point<f32>,
    margin: Edges<f32>,
) {
    tree.set_unrounded_layout(
        node,
        &BoxLayout {
            order: order as u32,
            location,
            size: output.size,
            scrollable_overflow_rect: output.scrollable_overflow_rect,
            scrollbar_size: Size::ZERO,
            border: metrics.border,
            padding: metrics.padding,
            margin,
        },
    );
}

#[cfg(test)]
mod tests;
