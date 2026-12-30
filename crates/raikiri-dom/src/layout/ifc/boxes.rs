//! Lay out a paragraph together with the boxes that sit in its lines.

use super::clear_breaks::ClearBreakIndex;
use super::flow::{
    FloatSnapshots, FlowGeometry, LineSpace, MAX_SPACE_RETRIES, line_space, resolve_indent,
    space_beside_floats,
};
use super::generated_atomics::logical_box;
use super::generated_blocks;
use super::geometry::IfcAxes;
use super::inline_boxes::{for_each_atomic, placed};
use super::positioned_runs::Placement;
use super::root::{IfcBoxFragment, IfcLines, IfcRoot, with_state};
use crate::Document;
use crate::fragment::FragmentationContext;
use crate::layout::context::{LayoutSession, TextGroupScope};
use crate::layout::dispatch::block_flow;
use crate::layout::dispatch::block_flow::context::{
    BlockContext, BlockFormattingContext, BoxProbe,
};
use crate::layout::dispatch::{
    fit_content_room, measure_against_parent_height, pads_by_percentage_on_physical_axes,
    with_orthogonal_fit_content,
};
use crate::layout::float_shape::FlowAxes;
use crate::layout::protocol::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, CollapsibleMarginSet, FloatDirection,
    LayoutInput, LayoutOutput, NodeId, OofCandidate, OofCandidates, OofPosition,
    OofPositioningArea, RequestedAxis, RunMode, SizingMode,
};
use crate::layout::style_views::ReadRole;
use raikiri_layout_geometry::{BoxLayout, Edges, Line, Point, Size};
use raikiri_layout_style::values::{
    self, AlignContentKeyword, BoxSizing, Clear, Display, ExpandedDimension, LengthPercentageAuto,
    MaybeResolve, Overflow, Position, ResolveOrZero,
};
use raikiri_layout_style::{LengthProperty, OwnedPropertyOverride};
use raikiri_style::PseudoElem;
use raikiri_style::property::{DisplayValue, PositionValue};
use raikiri_traits::NodeKind;
use shodo::geometry::{Direction, WritingMode};
use shodo::style::{LineOptions, TextGroupAlign};
use shodo::{
    AtomicIntrinsic, AtomicIntrinsics, AtomicSize, AtomicSizes, BreakToken, FloatClear,
    FloatCursor, FloatIntrinsic, FloatSide, LineConstraint, LineResult,
};
use std::collections::{HashMap, HashSet};

mod oof_index;
use oof_index::StaticFallbackIndex;
pub(crate) use oof_index::first_anchors;

/// A child of an ifc root that is not part of the paragraph's text: it is
/// laid out as a box of its own and painted by the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IfcBox {
    pub(crate) node: usize,
    pub(crate) kind: IfcBoxKind,
}

/// How a box sits in the paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IfcBoxKind {
    Float,
    Atomic,
    /// A block child of the root: it ends the line before it, and the lines
    /// after it start below it.
    Block,
    /// An absolutely positioned (or fixed) box: it takes no room on the
    /// lines and is placed against the root once they are final.
    OutOfFlow,
}

/// A float met while laying out the current line. Defer placement in the
/// shared context until the line is final.
#[derive(Clone, Debug)]
pub(crate) struct TentativeFloat {
    pub(crate) node: usize,
    pub(crate) direction: FloatDirection,
    pub(crate) clear: Clear,
    pub(crate) margin_box: Size<f32>,
    pub(crate) margin: Edges<f32>,
    /// What `perform_child_layout` returned for the float.
    pub(crate) output: LayoutOutput,
    /// The float area that `shape-outside` gives the float, in the
    /// coordinates of its margin box, in a horizontal root.
    shape: Option<std::sync::Arc<crate::layout::float_shape::FloatShape>>,
    /// Content of the line comes before the float.
    late: bool,
}

struct RunBoxesOutcome {
    lines: IfcLines,
    continuation: Option<BreakToken>,
    atomic_outputs: Vec<(usize, LayoutOutput)>,
    /// The generated block still open where the segment stopped.
    open_block: Option<generated_blocks::OpenBlock>,
    /// Where the next segment's first line starts.
    next_start: LineStart,
}

/// What the engine knows of the line a break token starts, for the indent it
/// gives that line (CSS Text 3 §8.1).
#[derive(Clone, Copy, Debug)]
struct LineStart {
    /// The paragraph's first line.
    first: bool,
    /// A line after a forced break or a block.
    after_forced: bool,
    // Marker consumption survives fragmentainers independently of text-indent.
    marker_pending: bool,
}

impl LineStart {
    const PARAGRAPH: Self = Self {
        first: true,
        after_forced: false,
        marker_pending: true,
    };
}

struct FragmentedFloatOutput<'a> {
    perform: bool,
    adjoins_top_margin: bool,
    fragmentainer: Option<usize>,
    placements: &'a mut Vec<IfcBoxFragment>,
    earliest_float_top: &'a mut f32,
    oof_candidates: &'a mut OofCandidates,
    /// The floats kept for the lines of out-of-flow boxes, if any are.
    float_views: &'a mut Option<FloatSnapshots>,
    /// The paragraph whose lines the float comes in with and the index of
    /// its line, to keep for the page walk; `None` when not kept.
    anchor: Option<(usize, usize)>,
}

/// Resolve what the root's percentages refer to before its lines are laid
/// out: the offsets of its relatively positioned inline elements, and the
/// percentage margins and padding of its inline boxes against the inline
/// size the lines are broken at. In columns that is the column width, as
/// the column box is the containing block of the content (CSS Multicol 1
/// §2); a vertical root's is its physical height (CSS Writing Modes 4 §7.2).
fn resolve_root_percentages(tree: &mut LayoutSession<'_>, idx: usize, geometry: &FlowGeometry) {
    let (nodes, ifc) = (&mut tree.document.nodes, &mut tree.document.ifc);
    let Some(root) = nodes[idx].ifc.as_mut() else {
        return;
    };
    root.resolve_percent_offsets(geometry.content_size.width);
    if let Some(state) = ifc.as_mut() {
        root.resolve_percent_edges(geometry.width, &mut state.layout_cx, &state.fonts);
    }
}

/// [`layout_with_boxes_in`] for a root whose margins stay inside it.
#[cfg(test)]
pub(crate) fn layout_with_boxes(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    geometry: FlowGeometry,
    block_ctx: Option<&mut BlockContext<'_>>,
    perform: bool,
) -> IfcLines {
    layout_with_boxes_in(tree, idx, geometry, block_ctx, perform, false, false)
}

/// Lay the paragraph out with its boxes against `block_ctx` (the parent's
/// context) or a context of its own. When `perform` is true, floats are
/// committed to the context and the boxes get their final layouts.
///
/// `top_margin_escapes` keeps adjoining leading margins out of the root's
/// internal coordinates and returns their full set in
/// [`IfcLines::leading_block_margin`].
/// `bottom_margin_escapes` is set for a root whose bottom margin may collapse
/// with the bottom margins of its last block child: the root is in its
/// parent's formatting context and has no bottom padding, border or height
/// in between. Those margins are then returned in
/// [`IfcLines::escaping_margin`] instead of being added to the height.
pub(crate) fn layout_with_boxes_in(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    geometry: FlowGeometry,
    block_ctx: Option<&mut BlockContext<'_>>,
    perform: bool,
    top_margin_escapes: bool,
    bottom_margin_escapes: bool,
) -> IfcLines {
    resolve_root_percentages(tree, idx, &geometry);
    let Some(mut root) = tree.nodes[idx]
        .ifc
        .as_ref()
        .map(|root| root.without_lines())
    else {
        return IfcLines {
            width: geometry.width,
            lines: std::sync::Arc::new(Vec::new()),
            object_text_prefixes: Default::default(),

            oof_candidates: OofCandidates::new(),
            height: 0.0,
            beside_floats: false,
            below_floats: false,
            external_float_gap: 0.0,
            discarded_float_gap: 0.0,
            escaping_margin: CollapsibleMarginSet::ZERO,
            leading_block_margin: None,
            leading_block_baseline: None,
            block_line_starts: Vec::new(),
            generated_block_starts: Vec::new(),
            generated_block_lines: Vec::new(),
            first_block_start: None,
            block_starts: Vec::new(),
            flow_end: 0.0,
            clamp_height_cap: None,
            block_ends: Vec::new(),
            block_boxes: Vec::new(),
            shifts: super::root::LineShifts::default(), // cov:ignore: empty IFC fallback has no runtime placement to measure.
            fragment_box_placements: Vec::new(), // cov:ignore: empty IFC fallback has no runtime placement to measure.
            fragmentainer_line_ranges: None, // cov:ignore: empty IFC fallback has no runtime placement to measure.
            unfragmented_tail_column: None,
            placed_blocks: Vec::new(),
            forced_breaks: Vec::new(),
            line_floats: None,
        };
    };
    // One inner function takes the context from both arms: the caller's
    // context and a local one cannot share a lifetime, because the pointee of
    // `&mut BlockContext<'_>` is invariant.
    let outer_group = tree.context.text_group;
    let own_group = root.options.text_group_align != TextGroupAlign::None;
    match block_ctx {
        Some(ctx) => {
            join_group(tree, &mut root);
            if own_group {
                root.options.group_padding = own_group_padding(
                    tree,
                    idx,
                    &root,
                    geometry,
                    ctx,
                    (false, top_margin_escapes, bottom_margin_escapes),
                    outer_group,
                );
            }
            let lines = run_boxes(
                tree,
                idx,
                &root,
                geometry,
                ctx,
                perform,
                false,
                top_margin_escapes,
                bottom_margin_escapes,
            );
            leave_group(tree, own_group, &lines, outer_group);
            lines
        }
        None => {
            let mut bfc = BlockFormattingContext::new();
            let mut ctx = bfc.root_block_context();
            let inline_insets = geometry.inline_axis_insets();
            ctx.set_width(geometry.width + inline_insets.0 + inline_insets.1);
            join_group(tree, &mut root);
            if own_group {
                root.options.group_padding = own_group_padding(
                    tree,
                    idx,
                    &root,
                    geometry,
                    &mut ctx,
                    (true, false, false),
                    outer_group,
                );
            }
            let lines = run_boxes(
                tree, idx, &root, geometry, &mut ctx, perform, true, false, false,
            );
            leave_group(tree, own_group, &lines, outer_group);
            lines
        }
    }
}

/// Take the group the root's lines belong to, when it declares none of its
/// own: a group rooted above reaches its lines through the block context.
fn join_group(tree: &LayoutSession<'_>, root: &mut IfcRoot) {
    if let (TextGroupAlign::None, TextGroupScope::Applying { align, padding }) =
        (root.options.text_group_align, tree.context.text_group)
    {
        root.options.text_group_align = align;
        root.options.group_padding = padding;
    }
}

/// Report the root's lines to the group measuring them, and restore the
/// scope the root's own group replaced.
fn leave_group(
    tree: &mut LayoutSession<'_>,
    own_group: bool,
    lines: &IfcLines,
    outer: TextGroupScope,
) {
    if own_group {
        // A root with its own group measures and pads itself.
        tree.context.text_group = outer;
    } else if matches!(tree.context.text_group, TextGroupScope::Probing) {
        tree.context.text_group_shortest =
            shortest_remaining(lines, tree.context.text_group_shortest);
    }
}

/// The least space a non-empty line of `lines` leaves unfilled, or `other`
/// when that is less.
fn shortest_remaining(lines: &IfcLines, other: Option<f32>) -> Option<f32> {
    let remaining = lines.lines.iter().filter(|line| !line.is_empty());
    remaining
        .map(shodo::Line::remaining_inline_size)
        .chain(other)
        .reduce(f32::min)
}

/// [`group_padding`] for a root that declares a group, unless it sits in a
/// group being measured or skipped: its lines are not part of that group, so
/// it is laid out once, unpadded, and its descendants do not join anything.
fn own_group_padding(
    tree: &mut LayoutSession<'_>,
    owner: usize,
    root: &IfcRoot,
    geometry: FlowGeometry,
    ctx: &mut BlockContext<'_>,
    (local, top_margin_escapes, bottom_margin_escapes): (bool, bool, bool),
    outer: TextGroupScope,
) -> f32 {
    if matches!(outer, TextGroupScope::Probing | TextGroupScope::Skipping) {
        tree.context.text_group = TextGroupScope::Skipping;
        0.0
    } else {
        group_padding(
            tree,
            owner,
            root,
            geometry,
            ctx,
            local,
            top_margin_escapes,
            bottom_margin_escapes,
        )
    }
}

/// The padding `text-group-align` takes from every line of the root: the
/// shortest space a line leaves unfilled (CSS Text 4, group alignment). The
/// lines are laid out once without it to find that space, against a copy of
/// the float context, and with the gaps planned above the lines of `owner`,
/// the root's node, as the real layout leaves them; group padding only takes
/// space a line leaves, so the lines break the same with it.
///
/// The lines of descendant blocks in the same block formatting context take
/// part too, through the group scope of the layout context; a root split
/// across fragmentainers is not group-aligned. The scope is left applying
/// the padding for the real layout of the root's block children.
#[allow(clippy::too_many_arguments)]
fn group_padding(
    tree: &mut LayoutSession<'_>,
    owner: usize,
    root: &IfcRoot,
    geometry: FlowGeometry,
    ctx: &mut BlockContext<'_>,
    local: bool,
    top_margin_escapes: bool,
    bottom_margin_escapes: bool,
) -> f32 {
    if root.options.text_group_align == TextGroupAlign::None {
        return 0.0;
    }
    let align = root.options.text_group_align;
    tree.context.text_group = TextGroupScope::Probing;
    tree.context.text_group_shortest = None;
    let saved = ctx.snapshot();
    let probe = run_boxes_segment(
        tree,
        Some(owner),
        root,
        geometry,
        ctx,
        false,
        local,
        top_margin_escapes,
        bottom_margin_escapes,
        root.line_paragraph.start_token(),
        None,
        None,
        false,
        None,
        LineStart::PARAGRAPH,
    );
    ctx.restore(&saved);
    // The block children laid out by the probe reported their lines to the
    // scope; the root's own lines join them.
    let reported = tree.context.text_group_shortest.take();
    let padding = shortest_remaining(&probe.lines, reported).unwrap_or(0.0);
    tree.context.text_group = TextGroupScope::Applying { align, padding };
    padding
}

/// Lay an IFC root across horizontal fragmentainers with a fresh float context per column.
pub(crate) fn layout_with_boxes_in_fragmentainers(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    geometry: FlowGeometry,
    context: FragmentationContext,
    perform: bool,
) -> IfcLines {
    resolve_root_percentages(tree, idx, &geometry);
    if perform {
        tree.outside_marker_leading.clear(idx);
    }
    let Some(root) = tree.nodes[idx]
        .ifc
        .as_ref()
        .map(|root| root.without_lines())
    else {
        return IfcLines {
            width: geometry.width,
            lines: std::sync::Arc::new(Vec::new()),
            object_text_prefixes: Default::default(),

            oof_candidates: OofCandidates::new(),
            height: 0.0,
            beside_floats: false,
            below_floats: false,
            external_float_gap: 0.0,
            discarded_float_gap: 0.0,
            escaping_margin: CollapsibleMarginSet::ZERO,
            leading_block_margin: None,
            leading_block_baseline: None,
            block_line_starts: Vec::new(),
            generated_block_starts: Vec::new(),
            generated_block_lines: Vec::new(),
            first_block_start: None,
            block_starts: Vec::new(),
            flow_end: 0.0,
            clamp_height_cap: None,
            block_ends: Vec::new(),
            block_boxes: Vec::new(),
            shifts: super::root::LineShifts::default(),
            fragment_box_placements: Vec::new(),
            fragmentainer_line_ranges: Some(Vec::new()),
            unfragmented_tail_column: None,
            placed_blocks: Vec::new(),
            forced_breaks: Vec::new(),
            line_floats: None,
        };
    };

    let mut token = root.line_paragraph.start_token();
    let mut next_start = LineStart::PARAGRAPH;
    let mut all_lines = Vec::new();
    let mut block_line_starts = Vec::new();
    let mut leading_block_baseline = None;
    let mut first_segment = true;
    let mut generated_block_lines = Vec::new();
    let mut shifts = super::root::LineShifts::default();
    let mut fragment_box_placements = Vec::new();
    let mut fragmentainer_line_ranges = Vec::new();
    let mut unfragmented_tail_column = None;
    let mut atomic_outputs = Vec::new();
    let mut oof_candidates = OofCandidates::new();
    let mut max_height = 0.0_f32;
    let mut beside_floats = false;
    let mut below_floats = false;
    let mut escaping_margin = CollapsibleMarginSet::ZERO;

    let fragmentainer_height = context.available_height.filter(|height| *height > 0.0);
    // A paragraph can need more columns than the declared count. Bound the
    // continuation loop by its source units and float span, then cap subpixel
    // fragmentainers. The final segment overflows unfragmented at the cap.
    const MAX_IFC_FRAGMENTAINERS: usize = 1_024;
    let float_columns = fragmentainer_height
        .map(|height| {
            let float_extent = root
                .boxes
                .iter()
                .filter(|box_| box_.kind == IfcBoxKind::Float)
                .map(|box_| {
                    measure_float(tree, box_.node, geometry)
                        .margin_box
                        .height
                        .max(0.0)
                })
                .sum::<f32>();
            (float_extent / height).ceil() as usize
        })
        .unwrap_or(0);
    let column_budget = root
        .line_paragraph
        .text()
        .len()
        .saturating_add(root.boxes.len())
        .saturating_add(float_columns)
        .saturating_add(context.column_count)
        .clamp(1, MAX_IFC_FRAGMENTAINERS);
    let mut source_float_placements = Vec::new();
    let mut source_float_ids = SourcePlacementIds::default();
    // A generated block that a column ends inside goes on in the next.
    let mut carried_block = None;
    for offset in 0..column_budget {
        let column = context.column_index.saturating_add(offset);
        let has_next = offset + 1 < column_budget;
        let segment_height = has_next.then_some(fragmentainer_height).flatten();
        let column_geometry = FlowGeometry {
            top_edge: if column == context.column_index {
                geometry.top_edge
            } else {
                0.0
            },
            ..geometry
        };
        let mut bfc = BlockFormattingContext::new();
        let mut ctx = bfc.root_block_context();
        let inline_insets = geometry.inline_axis_insets();
        ctx.set_width(geometry.width + inline_insets.0 + inline_insets.1);
        let carried_placements = if perform {
            carried_float_placements(
                tree,
                &source_float_placements,
                context.column_index,
                column,
                fragmentainer_height,
            )
        } else {
            Vec::new()
        };
        if let Some(height) = fragmentainer_height {
            seed_carried_floats(
                tree,
                &mut ctx,
                column_geometry,
                &source_float_placements,
                context.column_index,
                column,
                height,
            );
        }
        let mut outcome = run_boxes_segment(
            tree,
            Some(idx),
            &root,
            column_geometry,
            &mut ctx,
            perform,
            true,
            false,
            false,
            token,
            segment_height,
            Some(column),
            has_next,
            carried_block,
            next_start,
        );
        next_start = outcome.next_start;
        carried_block = outcome
            .open_block
            .map(|open| open.continued(fragmentainer_height.unwrap_or_default()));

        let line_start = all_lines.len();
        let line_count = outcome.lines.lines.len();
        // Only a block ahead of every line of the whole paragraph counts, in
        // the first fragmentainer, whose offsets the lines start from.
        if first_segment {
            leading_block_baseline =
                leading_block_baseline.or(outcome.lines.leading_block_baseline);
        }
        if !has_next
            && let Some(height) = fragmentainer_height
            && let Some(last) = outcome.lines.lines.last()
            && last.block_offset() + last.block_size() > height
        {
            unfragmented_tail_column = Some(column);
        }
        for (node, first) in outcome.lines.block_line_starts {
            block_line_starts.push((node, line_start + first));
        }
        generated_block_lines.extend(
            outcome
                .lines
                .generated_block_lines
                .iter()
                .map(|&(first, end)| (line_start + first, line_start + end)),
        );
        for (first, shift) in outcome.lines.shifts {
            shifts.push(line_start + first, shift);
        }
        if line_count > 0 {
            let first = outcome.lines.lines[0].block_offset();
            fragmentainer_line_ranges.push(crate::node::MulticolTextFragment {
                line_start,
                line_end: line_start + line_count,
                fragmentainer: column,
                x: context.column_offset_x(column) - context.column_offset_x(context.column_index),
                y: first,
            });
        }
        max_height = max_height.max(outcome.lines.height);
        beside_floats |= outcome.lines.beside_floats;
        below_floats |= outcome.lines.below_floats;
        escaping_margin = outcome.lines.escaping_margin;
        remember_source_placements(
            &mut source_float_placements,
            &mut source_float_ids,
            &outcome.lines.fragment_box_placements,
        );
        fragment_box_placements.extend(carried_placements);
        fragment_box_placements.extend(outcome.lines.fragment_box_placements);
        oof_candidates.append(&mut outcome.lines.oof_candidates);
        atomic_outputs.extend(outcome.atomic_outputs);
        let column_lines = std::sync::Arc::try_unwrap(outcome.lines.lines)
            .unwrap_or_else(|_| unreachable!("column lines have a single owner"));
        all_lines.extend(column_lines);

        first_segment = false;
        if let Some(next) = outcome.continuation {
            token = next;
        } else {
            break;
        }
    }

    all_lines.shrink_to_fit();
    let mut lines = std::sync::Arc::new(all_lines);
    if perform {
        truncate_for_text_overflow(tree, &root, &mut lines, geometry.width);
    }
    let mut result = IfcLines {
        width: geometry.width,
        lines: lines.clone(),
        object_text_prefixes: Default::default(),
        oof_candidates,
        height: max_height,
        beside_floats,
        below_floats,
        external_float_gap: 0.0,
        discarded_float_gap: 0.0,
        escaping_margin,
        leading_block_margin: None,
        leading_block_baseline,
        block_line_starts,
        generated_block_starts: Vec::new(),
        generated_block_lines,
        first_block_start: None,
        block_starts: Vec::new(),
        flow_end: 0.0,
        clamp_height_cap: None,
        block_ends: Vec::new(),
        block_boxes: Vec::new(),
        shifts,
        fragment_box_placements,
        fragmentainer_line_ranges: Some(fragmentainer_line_ranges),
        unfragmented_tail_column,
        placed_blocks: Vec::new(),
        forced_breaks: Vec::new(),
        line_floats: None,
    };
    if perform {
        let mut atomic_candidates =
            place_atomics(tree, &lines, &atomic_outputs, geometry, root.rtl);
        result.oof_candidates.append(&mut atomic_candidates);
        hide_truncated_atomics(tree, &lines, &atomic_outputs);
        offset_boxes_inside_relative_inlines(tree, idx, &root);
        super::records::record_inline_boxes(tree, idx, &root, &lines, &geometry, session_edges);
    }
    result
}

#[cfg(not(test))]
type SourcePlacementIds = HashSet<usize>;
#[cfg(test)]
type SourcePlacementIds = HashSet<
    tests::SourcePlacementId,
    std::hash::BuildHasherDefault<std::collections::hash_map::DefaultHasher>,
>;

fn remember_source_placements(
    sources: &mut Vec<IfcBoxFragment>,
    ids: &mut SourcePlacementIds,
    placements: &[IfcBoxFragment],
) {
    for placement in placements {
        #[cfg(test)]
        tests::SOURCE_INPUTS.with(|count| count.set(count.get() + 1));
        let id = placement.node_id;
        #[cfg(test)]
        let id = tests::SourcePlacementId::from(id);
        let fresh = ids.insert(id);
        #[cfg(test)]
        if !fresh {
            tests::SOURCE_DUPLICATES.with(|count| count.set(count.get() + 1));
        }
        if fresh {
            sources.push(*placement);
        }
    }
}

// cov:ignore: carried placements are exercised by the ignored flex-float WPT.
fn carried_float_placements(
    tree: &LayoutSession<'_>,
    sources: &[IfcBoxFragment],
    first_column: usize,
    column: usize,
    fragmentainer_height: Option<f32>,
) -> Vec<IfcBoxFragment> {
    let Some(height) = fragmentainer_height.filter(|height| *height > 0.0) else {
        return Vec::new();
    };
    let column_origin = column.saturating_sub(first_column) as f32 * height;
    sources
        .iter()
        .filter(|source| source.fragmentainer < column)
        .filter_map(|source| {
            let source_origin = source.fragmentainer.saturating_sub(first_column) as f32 * height;
            let source_y = source_origin + source.rect.y;
            (source_y + source.rect.height > column_origin).then_some(IfcBoxFragment {
                node_id: source.node_id,
                fragmentainer: column,
                rect: crate::fragment::FragmentRect {
                    y: source.rect.y - (column - source.fragmentainer) as f32 * height,
                    ..source.rect
                },
            })
        })
        .filter(|placement| tree.physical_style(placement.node_id).float().is_floated())
        .collect()
}

// cov:ignore: carried float seeding is exercised by the ignored flex-float WPT.
fn seed_carried_floats(
    tree: &LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    geometry: FlowGeometry,
    sources: &[IfcBoxFragment],
    first_column: usize,
    column: usize,
    fragmentainer_height: f32,
) {
    if fragmentainer_height <= 0.0 {
        return;
    }
    let column_origin = column.saturating_sub(first_column) as f32 * fragmentainer_height;
    for source in sources
        .iter()
        .filter(|source| source.fragmentainer < column)
    {
        let layout = tree.nodes[source.node_id].layout;
        let margin = resolved_margins(tree, source.node_id, geometry.width);
        let source_column_origin =
            source.fragmentainer.saturating_sub(first_column) as f32 * fragmentainer_height;
        let float_top = source_column_origin + source.rect.y - margin.top;
        let float_bottom = float_top + source.rect.height + margin.top + margin.bottom;
        let visible_top = float_top.max(column_origin);
        let visible_bottom = float_bottom.min(column_origin + fragmentainer_height);
        if visible_bottom <= visible_top {
            continue;
        }
        let style = tree.physical_style(source.node_id);
        ctx.place_floated_box(
            Size {
                width: layout.size.width + margin.left + margin.right,
                height: visible_bottom - visible_top,
            },
            geometry.top_edge + visible_top - column_origin,
            FloatDirection::from_float(style.float()).unwrap_or(FloatDirection::Left),
            style.clear(),
            false,
        );
    }
}

/// The line loop. `local` is true when the context is this paragraph's own,
/// which makes the paragraph a block formatting context that contains its
/// floats and its children's margins. `bottom_margin_escapes` is described
/// at [`layout_with_boxes_in`].
#[allow(clippy::too_many_arguments)]
fn run_boxes(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    root: &IfcRoot,
    geometry: FlowGeometry,
    ctx: &mut BlockContext<'_>,
    perform: bool,
    local: bool,
    top_margin_escapes: bool,
    bottom_margin_escapes: bool,
) -> IfcLines {
    if perform {
        tree.outside_marker_leading.clear(idx);
    }
    let mut outcome = run_boxes_segment(
        tree,
        Some(idx),
        root,
        geometry,
        ctx,
        perform,
        local,
        top_margin_escapes,
        bottom_margin_escapes,
        root.line_paragraph.start_token(),
        None,
        None,
        false,
        None,
        LineStart::PARAGRAPH,
    );
    if root.line_clamp.is_clamped() {
        with_state(tree, |state| {
            super::flow::clamp_lines(
                root,
                &mut outcome.lines,
                &mut state.layout_cx,
                geometry.width,
                geometry.height_cap,
                perform,
            );
        });
    }
    if perform {
        truncate_for_text_overflow(tree, root, &mut outcome.lines.lines, geometry.width);
        let mut atomic_candidates = place_atomics(
            tree,
            &outcome.lines.lines,
            &outcome.atomic_outputs,
            geometry,
            root.rtl,
        );
        outcome.lines.oof_candidates.append(&mut atomic_candidates);
        hide_truncated_atomics(tree, &outcome.lines.lines, &outcome.atomic_outputs);
        offset_boxes_inside_relative_inlines(tree, idx, root);
        super::records::record_inline_boxes(
            tree,
            idx,
            root,
            &outcome.lines.lines,
            &geometry,
            session_edges,
        );
    }
    outcome.lines
}

#[allow(clippy::too_many_arguments)]
fn run_boxes_segment(
    tree: &mut LayoutSession<'_>,
    owner: Option<usize>,
    root: &IfcRoot,
    geometry: FlowGeometry,
    ctx: &mut BlockContext<'_>,
    perform: bool,
    local: bool,
    top_margin_escapes: bool,
    bottom_margin_escapes: bool,
    mut token: BreakToken,
    fragmentainer_height: Option<f32>,
    fragmentainer: Option<usize>,
    has_next_fragmentainer: bool,
    mut open_block: Option<generated_blocks::OpenBlock>,
    start: LineStart,
) -> RunBoxesOutcome {
    layout_phase!(lines);
    // The rendered legend of a fieldset is laid out in the content box of the
    // fieldset; the part of it below the border takes room off the height
    // the percentages of the other boxes resolve against.
    let legend_geometry = geometry;
    let mut geometry = geometry;
    if let Some(legend) = root.legend
        && geometry.definite_height.is_some()
    {
        let offset = legend_block_child(tree, legend, geometry, false).next_y;
        geometry.definite_height = geometry
            .definite_height
            .map(|height| (height - offset).max(0.0));
    }
    let FlowGeometry {
        width, top_edge, ..
    } = geometry;
    // The page walk keeps the line each float of the paragraph comes in
    // with, from the layout that places it; a paragraph broken into
    // fragmentainers keeps none.
    if perform
        && let Some(owner) = owner
        && let Some(floats) = tree.context.anchored_floats.remove(&owner)
    {
        for float in floats {
            if tree
                .context
                .float_anchors
                .get(&float)
                .is_some_and(|&(paragraph, _)| paragraph == owner)
            {
                tree.context.float_anchors.remove(&float);
            }
        }
    }
    let anchor_root = owner.filter(|_| perform && fragmentainer.is_none());
    let mut marker_pending = if start.marker_pending {
        root.outside_marker_height
    } else {
        None
    };
    let mut candidate_leading = 0.0;
    // Where the last line ended, while the next line may still follow it
    // directly, and how far the line being laid out moves up into it to share
    // the leading around their ruby annotations.
    let mut previous_end: Option<f32> = None;
    let mut shared_leading = 0.0;
    let mut shared_tried = false;
    let mut options = root.options;
    options.text_indent.length = resolve_indent(root.indent, width);
    // Atomic inlines are sized once, before any line: their width does not
    // depend on the line they land in.
    let atomics = measure_atomics(tree, root, geometry);
    // Keeps the paragraph's own floats inside its content box.
    let inline_insets = geometry.inline_axis_insets();
    ctx.apply_content_box_inset([inline_insets.0, inline_insets.1]);

    if !top_margin_escapes {
        ctx.commit_strut();
    }
    let inherited_float_end =
        (ctx.cleared_threshold(Clear::Both).unwrap_or(top_edge) - top_edge).max(0.0);
    let mut earliest_float_top = f32::INFINITY;
    let mut cursor: Option<FloatCursor> = None;
    let mut first_late: Option<FloatCursor> = None;
    let mut y = 0.0_f32;
    // The gaps the page walk asks for above the lines it moved past a page
    // edge, away from the floats beside them: the lines from each gap on are
    // broken against the floats where they land (see
    // `float_resumption::Plan::line_gaps`).
    let line_gaps = owner
        .filter(|_| fragmentainer.is_none() && root.writing_mode == WritingMode::HorizontalTb)
        .map_or(&[][..], |owner| {
            tree.context.float_resumptions.line_gaps(owner)
        })
        .to_vec();
    let mut gap_cursor = 0;
    // Where the last gap left the flow, and how tall it is: a gap that no
    // line or block follows, as when the paragraph now ends above it, is
    // taken back.
    let mut last_gap: Option<(f32, f32)> = None;
    let mut lines: Vec<shodo::Line> = Vec::new();
    let mut tentative: Vec<TentativeFloat> = Vec::new();
    let mut deferred: Vec<TentativeFloat> = Vec::new();
    let mut withdrawn: Vec<usize> = Vec::new();
    let mut assumed_height = 0.0_f32;
    let mut retries = 0;
    let mut beside = false;
    // Whether floats from outside the paragraph moved some line it keeps
    // down below them, to where it fits, and whether they moved the line
    // being laid out.
    let mut below = false;
    let mut moving_below = false;
    // The floats met on the line being laid out, one after the other. Each
    // float on the side the line starts from moves the offset of its start,
    // and the engine keeps what it scanned of the line only for the offset
    // it scanned it from, so a line with many floats would be scanned and
    // indexed once for every one of them. Once more than `HELD_AFTER_FLOATS`
    // of them have been met, the engine is asked about the real width of the
    // space from the offset it was asked about before. The offset places the
    // tab stops and moves the content, but without tabs it does not move
    // where the line breaks, so the floats are met just the same: a float
    // after content is taken from a held offset only then, and a float at the
    // start of the line always, as nothing of the line comes before it. The
    // space that decides where the floats go stays the real one, and the line
    // is asked for again in the real space before it is taken.
    let mut met_floats = 0;
    let mut held_offset: Option<f32> = None;
    let breaks_without_offset = !root.line_paragraph.text().contains('\t');
    #[cfg(test)]
    let mut previous_offset: Option<f32> = None;
    // Top of the lowest float this paragraph has placed, from its content
    // box: a later float may not be placed above it (CSS 2.1 9.5.1 rule 5).
    let mut ceiling = f32::NEG_INFINITY;
    // Every float of a line is met, may be withdrawn and is met again, and
    // the line may be retried for its height; more calls than that for one
    // line mean the loop does not converge.
    let max_calls = 3 * root.boxes.len() + MAX_SPACE_RETRIES + 3;
    let mut moves = 0;
    let mut calls = 0;
    // Bottom of the floats inside block children, from the content-box top.
    let mut block_floats_bottom = f32::NEG_INFINITY;
    // Vertical margins after the last block child that are not placed yet:
    // they collapse with the next block child's top margins, and are added in
    // full before a line (margins never collapse with a line box; CSS 2.1
    // 8.3.1).
    let mut pending = CollapsibleMarginSet::ZERO;
    // The collapsed top margins of a block child that starts the paragraph,
    // with no line, float or other margin above it.
    let mut leading_block_margin = None;
    let mut leading_block_baseline = None;
    let mut leading_margin_open = true;
    let mut block_line_starts = Vec::new();
    let mut generated_block_starts = Vec::new();
    let mut generated_block_lines = Vec::new();
    // The first lines of the generated blocks open at this point, with
    // their entries in `block_starts`: a block carried from the previous
    // fragmentainer starts here.
    let mut generated_open: Vec<(usize, Option<usize>)> = if open_block.is_some() {
        vec![(0, None)]
    } else {
        Vec::new()
    };
    let mut first_block_start = None;
    let mut leading_unordered = false;
    let mut block_starts: Vec<(usize, usize, f32)> = Vec::new();
    let mut block_ends = Vec::new();
    let mut block_boxes = Vec::new();
    let mut fragment_box_placements = Vec::new();
    let mut oof_candidates = OofCandidates::new();
    // The floats kept for the lines that the paragraph's inline-level
    // out-of-flow boxes may sit on alone.
    let mut float_views = if fragmentainer.is_none() {
        FloatSnapshots::new(&root.boxes, |node| tree.has_inline_static_position(node))
    } else {
        None
    };
    let mut continuation = None;
    // `open_block` is the block-level `::before` or `::after` whose lines
    // are being laid out: its start token was met and its end token was not.
    // The tokens come in document order; the cursor is the block of the next.
    let mut block_cursor = 0;
    // The boxes of the generated blocks closed so far, and the forced page
    // breaks they ask for.
    let mut placed_blocks = Vec::new();
    let mut forced_breaks = Vec::new();
    let horizontal = root.writing_mode == WritingMode::HorizontalTb;
    // The next line follows a forced break or a block: the engine treats it
    // as such for `text-indent: each-line`.
    let mut after_forced = start.after_forced;

    loop {
        calls += 1;
        if calls > max_calls {
            debug_assert!(false, "the line loop does not converge");
            break;
        }
        // Where the next line starts if it is a line: below the margins
        // still pending.
        let mut line_y = if top_margin_escapes && leading_margin_open {
            y
        } else {
            y + pending.resolve()
        };
        let follows = previous_end.is_some_and(|end| (line_y - end).abs() < 0.001);
        if follows {
            line_y -= shared_leading;
        } else {
            shared_leading = 0.0;
        }
        if let Some(&(top, gap)) = line_gaps.get(gap_cursor)
            && line_y >= top - 0.01
        {
            gap_cursor += 1;
            y += gap;
            line_y += gap;
            last_gap = Some((y, gap));
            // The gap was measured from where the line started when it
            // shared leading with the line before: it keeps doing so.
            if let Some(end) = previous_end.as_mut() {
                *end += gap;
            }
        }
        let floats_from_bottom = root.writing_mode == WritingMode::SidewaysLr;
        let base = from_line_left(
            line_space(
                ctx,
                inline_insets.0,
                top_edge,
                width,
                line_y,
                assumed_height,
            ),
            floats_from_bottom,
            width,
        );
        // The room that the placed floats take from the line by their margin
        // boxes, which is where a float of the line goes.
        let box_base = box_space_base(
            ctx,
            base,
            (inline_insets.0, top_edge, width),
            line_y,
            assumed_height,
            floats_from_bottom,
        );
        let space = narrow_to_block(
            shorten(
                base,
                box_base,
                &tentative,
                floats_from_bottom,
                Some(assumed_height),
            ),
            open_block.as_ref(),
            width,
        );
        let box_space = if ctx.has_float_shapes() || tentative.iter().any(|f| f.shape.is_some()) {
            narrow_to_block(
                shorten(box_base, box_base, &tentative, floats_from_bottom, None),
                open_block.as_ref(),
                width,
            )
        } else {
            space
        };
        // The lines of a generated block take its own alignment and indent.
        // Its content is part of the paragraph's text, so its lines keep the
        // paragraph's base direction.
        let (line_options, first_line) = open_block
            .as_ref()
            .map_or((options, start.first && lines.is_empty()), |open| {
                open.line_options(lines.len())
            });
        let mut constraint = line_constraint(root, width, space, open_block.is_some());
        let held = match held_offset.take() {
            Some(offset) if offset != constraint.inline_start_offset => {
                constraint.inline_start_offset = offset;
                true
            }
            _ => false,
        };
        // The engine scans a line again when the offset it is asked about
        // moves.
        #[cfg(test)]
        {
            let offset = constraint.inline_start_offset;
            if previous_offset.is_some_and(|previous| previous != offset) {
                tests::ASKED_START_CHANGES.with(|count| count.set(count.get() + 1));
            }
            previous_offset = Some(offset);
        }
        let line_options = with_group_align(line_options, &options);
        constraint.block_offset = line_y;
        constraint.block_start_leading = candidate_leading;
        constraint.floats_placed_through = cursor;
        // The state is taken only for the engine call: measuring a float
        // below lays out another node, which may be an ifc root itself.
        let result = tree
            .context
            .prebroken
            .remove(&token)
            .filter(|p| p.matches(&line_options, &constraint, &atomics.sizes))
            .map(super::prebreak::Prepared::into_result)
            .or_else(|| {
                with_state(tree, |state| {
                    #[cfg(feature = "rendering-diagnostics")]
                    crate::rendering_diagnostics::record(|work| work.line_calls += 1);
                    root.line_paragraph.next_line(
                        &mut state.layout_cx,
                        token,
                        &line_options,
                        &constraint,
                        &atomics.sizes,
                    )
                })
            });
        let Some(result) = result else { break };
        // What the engine says from a held offset holds only for the floats
        // it meets.
        if held && !matches!(result, LineResult::FloatEncountered { .. }) {
            continue;
        }
        match result {
            LineResult::FloatEncountered {
                node,
                float_cursor,
                inline_position,
                ..
            } => {
                let node = node.0 as usize;
                let indent = line_indent(&line_options, first_line, after_forced);
                let starts_line = inline_position <= indent + 0.01;
                if held && !starts_line && !breaks_without_offset {
                    continue;
                }
                cursor = Some(float_cursor);
                // A withdrawal rewinds the cursor, so a float that already
                // waits for the next line can be met again.
                if deferred.iter().any(|f| f.node == node) {
                    continue;
                }
                let mut float = measure_float(tree, node, geometry);
                // Negative inline margins can make a later float appear to
                // start the line; it still belongs to the uncommitted suffix.
                float.late = !starts_line || first_late.is_some();
                if float.late {
                    first_late =
                        Some(first_late.map_or(float_cursor, |first| first.min(float_cursor)));
                }
                // `space` already has the tentative floats taken off. A float
                // with no other float beside it is placed where it is even
                // when it is wider than the line.
                let narrowed = !tentative.is_empty()
                    || narrowed_by_floats(box_space, open_block.as_ref(), width);
                let fits = float.margin_box.width <= box_space.inline_size || !narrowed;
                // A float that only fits below an earlier float may be
                // moved into the next fragmentainer. Do not commit its
                // intermediate position past this fragmentainer's bottom.
                if has_next_fragmentainer
                    && !fits
                    && let Some(height) = fragmentainer_height
                    && next_float_edge(ctx, top_edge, line_y, None)
                        .is_some_and(|edge| edge >= height)
                {
                    continuation = Some(token);
                    break;
                }
                // Clearance moves the float below the floats it clears,
                // whether they are placed already or only on this line.
                let clears_tentative = tentative.iter().any(|f| clears(float.clear, f.direction));
                let below = clears_tentative
                    || ceiling > line_y
                    || (float.clear != Clear::None
                        && ctx
                            .cleared_threshold(float.clear)
                            .is_some_and(|bottom| bottom > top_edge + line_y))
                    || pushed_below_line(tree, node, top_edge + line_y);
                // A float with nothing of the line before it does not wait
                // for the next line: it goes below the floats it does not
                // fit beside, and the content after it in the source wraps
                // beside it there (CSS 2.1 9.5.1 rules 6 and 8). The floats
                // already met on this line come before it in the source and
                // have no content before them either, so they are final too.
                if (!fits || below)
                    && starts_line
                    && first_late.is_none()
                    && deferred.is_empty()
                    && !withdrawn.contains(&node)
                {
                    for float in tentative.drain(..).chain(std::iter::once(float)) {
                        let node = float.node;
                        let top = commit_fragmented_float(
                            tree,
                            ctx,
                            float,
                            line_y,
                            geometry,
                            FragmentedFloatOutput {
                                perform,
                                adjoins_top_margin: false,
                                fragmentainer,
                                placements: &mut fragment_box_placements,
                                earliest_float_top: &mut earliest_float_top,
                                oof_candidates: &mut oof_candidates,
                                float_views: &mut float_views,
                                anchor: anchor_root.map(|root| (root, lines.len())),
                            },
                        );
                        ceiling = ceiling.max(top);
                        // A float that goes on to the page the text after it
                        // opens starts that page, and the lines come after
                        // it: none goes above it beside the floats left on
                        // the earlier page.
                        if top > line_y && tree.named_break_floats.binary_search(&node).is_ok() {
                            y = top;
                            pending = CollapsibleMarginSet::ZERO;
                            assumed_height = 0.0;
                            retries = 0;
                        }
                    }
                    continue;
                }
                // Floats are placed in source order (CSS 2.1 9.5.1 rule 5):
                // once one of this line waits for the next line, the later
                // ones wait too.
                if withdrawn.contains(&node) || !fits || below || !deferred.is_empty() {
                    deferred.push(float);
                } else {
                    tentative.push(float);
                    met_floats += 1;
                    #[cfg(test)]
                    if tests::NO_HELD_START.with(std::cell::Cell::get) {
                        met_floats = 0;
                    }
                    if met_floats > HELD_AFTER_FLOATS {
                        held_offset = Some(constraint.inline_start_offset);
                    }
                }
            }
            LineResult::Line(line) => {
                met_floats = 0;
                // Placing a float moved its anchor to a later line: take the
                // last such float back and lay the line out again without it.
                // A displaced float that already waits for the next line
                // takes no room from this one and needs nothing.
                let displaced = line
                    .displaced_floats()
                    .iter()
                    .rev()
                    .find(|(node, _)| tentative.iter().any(|f| f.node == node.0 as usize));
                // The first float after `through` when nothing but floats
                // comes before it on the next line: Chromium places such a
                // float on this line when the line's content leaves room for
                // it, the spaces before it hanging at the end of the line.
                // The engine indents the first line, and with `each-line` a
                // line after a forced break or a block; a hanging indent is on
                // every other line instead (CSS Text 3 §8.1).
                // The extent of the line's content from the start of its space.
                let indent = line_indent(&line_options, first_line, after_forced);
                let content = line.inline_size() + indent;
                // Only an object (a float, an atomic or an out-of-flow box)
                // right after the collapsible spaces at the break can be such
                // a float, which spares the other lines the look ahead.
                let object_after_break = line.break_reason() != shodo::BreakReason::Forced
                    && line.text()[line.text_range().end..]
                        .trim_start_matches([' ', '\t', '\n'])
                        .starts_with('\u{FFFC}');
                let (next_options, next_first) =
                    open_block.as_ref().map_or((line_options, false), |open| {
                        let (own, first) = open.line_options(lines.len() + 1);
                        (own, first)
                    });
                let after_break = |tree: &mut LayoutSession<'_>, through: Option<FloatCursor>| {
                    if !object_after_break {
                        return None;
                    }
                    let next = with_state(tree, |state| {
                        #[cfg(feature = "rendering-diagnostics")]
                        crate::rendering_diagnostics::record(|work| work.line_calls += 1);
                        root.line_paragraph.next_line(
                            &mut state.layout_cx,
                            line.break_token(),
                            &next_options,
                            &LineConstraint {
                                floats_placed_through: through,
                                ..constraint
                            },
                            &atomics.sizes,
                        )
                    });
                    match next {
                        Some(LineResult::FloatEncountered {
                            node,
                            inline_position,
                            float_cursor,
                            ..
                        }) if inline_position
                            <= line_indent(&next_options, next_first, false) + 0.01 =>
                        {
                            Some((node.0 as usize, float_cursor))
                        }
                        _ => None,
                    }
                };
                // A displaced float that comes right after the break stays.
                let stays = displaced.is_some_and(|&(node, earlier)| {
                    content <= space.inline_size + 0.01
                        && after_break(tree, earlier.before())
                            .is_some_and(|(met, _)| met == node.0 as usize)
                });
                if let Some(&(node, earlier)) = displaced.filter(|_| !stays) {
                    let node = node.0 as usize;
                    tentative.retain(|f| f.node != node);
                    withdrawn.push(node);
                    cursor = earlier.before();
                    continue;
                }
                let height = line.block_size();
                if is_empty_closure(tree, root, &line, width) {
                    // Empty inline closures around a block do not separate
                    // its adjoining margins or add a line box (CSS 2.2 9.4.2).
                    token = line.break_token();
                    after_forced = false;
                    continue;
                }
                let baseline = line.baseline(shodo::geometry::BaselineKind::Alphabetic)
                    - line.block_start_leading();
                let baseline = open_block
                    .as_ref()
                    .map_or(baseline, |open| open.first_baseline(line_y, baseline));
                // A line that takes no room, as a line of a margin alone in
                // quirks mode, is not one the marker sits on.
                let holds_marker = height > 0.0 || baseline > 0.0;
                let wanted = if holds_marker {
                    super::outside_marker::leading(marker_pending, baseline)
                } else {
                    0.0
                };
                if candidate_leading != wanted {
                    candidate_leading = wanted;
                    continue;
                }
                // The line moves up once: the floats beside it there can
                // change what it holds, and the line stays where it is then.
                let shared = lines.last().filter(|_| follows).map_or(0.0, |previous| {
                    super::flow::annotation_borrow(previous, &line, root.writing_mode)
                });
                if shared != shared_leading && !shared_tried {
                    shared_tried = true;
                    shared_leading = shared;
                    continue;
                }
                // The line may span more of an outer float than the height it
                // was assumed to have; lay it out again if the space for its
                // real height differs.
                let real_base = from_line_left(
                    line_space(ctx, inline_insets.0, top_edge, width, line_y, height),
                    floats_from_bottom,
                    width,
                );
                let real_boxes = box_space_base(
                    ctx,
                    real_base,
                    (inline_insets.0, top_edge, width),
                    line_y,
                    height,
                    floats_from_bottom,
                );
                let real = narrow_to_block(
                    shorten(
                        real_base,
                        real_boxes,
                        &tentative,
                        floats_from_bottom,
                        Some(height),
                    ),
                    open_block.as_ref(),
                    width,
                );
                if retries < MAX_SPACE_RETRIES && real != space {
                    assumed_height = height;
                    retries += 1;
                    continue;
                }
                // A float that the line broke before without meeting it
                // joins the line where it fits beside the line's content.
                if deferred.is_empty()
                    && let Some((node, float_cursor)) = after_break(tree, cursor)
                    && !withdrawn.contains(&node)
                {
                    let mut float = measure_float(tree, node, geometry);
                    // It goes below the floats it clears and the floats placed
                    // lower already, as the floats it meets do.
                    let below = ceiling > line_y
                        || tentative.iter().any(|f| clears(float.clear, f.direction))
                        || ctx
                            .cleared_threshold(float.clear)
                            .is_some_and(|bottom| bottom > top_edge + line_y)
                        || pushed_below_line(tree, node, top_edge + line_y);
                    if !below && content + float.margin_box.width <= box_space.inline_size + 0.01 {
                        float.late = true;
                        first_late =
                            Some(first_late.map_or(float_cursor, |first| first.min(float_cursor)));
                        cursor = Some(float_cursor);
                        tentative.push(float);
                        continue;
                    }
                }
                if !lines.is_empty() // cov:ignore: continuation requires lines to overflow a fragmentainer and is exercised by the ignored flex-float WPT.
                    && fragmentainer_height.is_some_and(|limit| line_y + height > limit + 0.001)
                {
                    continuation = Some(token); // cov:ignore: this continuation branch is exercised by the ignored flex-float WPT.
                    break; // cov:ignore: this continuation branch is exercised by the ignored flex-float WPT.
                } // cov:ignore: continuation requires lines to overflow a fragmentainer and is exercised by the ignored flex-float WPT.
                // A line that does not fit beside the floats is moved down
                // until it fits or no float is left beside it (CSS 2.1 9.5).
                // Only its leading floats keep their place at this offset;
                // floats met after content follow the line when it moves.
                // A float met after content of the line sits beside that
                // content only while the line holds both. When the floats
                // that come after content leave too little room for the line,
                // they go below it instead of pushing the line below them,
                // last first and only as many as it takes (CSS 2.1 9.5.1
                // rules 6 and 8). That also holds when the line overflows the
                // room it has with no float beside it, as a line that cannot
                // wrap does. When floats at the start of the line are the
                // cause, the line moves below them as before and the later
                // floats stay beside it.
                let late_room: f32 = tentative
                    .iter()
                    .filter(|f| f.late)
                    .map(|f| f.margin_box.width)
                    .sum();
                let mut taken = 0;
                if content > space.inline_size + 0.01
                    && (content <= space.inline_size + late_room + 0.01
                        || content > base.inline_size + 0.01)
                    && !open_block
                        .as_ref()
                        .is_some_and(generated_blocks::OpenBlock::avoids_floats)
                {
                    let mut room = space.inline_size;
                    for float in tentative.iter().rev().take_while(|f| f.late) {
                        if content <= room + 0.01 {
                            break;
                        }
                        room += float.margin_box.width;
                        taken += 1;
                    }
                }
                if taken > 0 {
                    // They come before the floats that wait already, in
                    // source order.
                    let kept = tentative.len() - taken;
                    deferred.splice(0..0, tentative.drain(kept..));
                    continue;
                }
                let narrowed = narrowed_by_floats(space, open_block.as_ref(), width);
                // A line that cannot wrap overflows where it is instead: moving
                // it below the floats would act as a soft wrap. A box that
                // keeps clear of the floats has none beside its lines.
                let overflows = narrowed
                    && !open_block
                        .as_ref()
                        .is_some_and(generated_blocks::OpenBlock::avoids_floats)
                    && !root.line_is_nowrap(&line)
                    && line.inline_size() + indent > space.inline_size + 0.01
                    && moves < MAX_LINE_MOVES;
                if overflows {
                    let leading = tentative.iter().take_while(|float| !float.late).count();
                    for float in tentative.drain(..leading) {
                        ceiling = ceiling.max(commit_fragmented_float(
                            tree,
                            ctx,
                            float,
                            line_y,
                            geometry,
                            FragmentedFloatOutput {
                                perform,
                                adjoins_top_margin: false,
                                fragmentainer,
                                placements: &mut fragment_box_placements,
                                earliest_float_top: &mut earliest_float_top,
                                oof_candidates: &mut oof_candidates,
                                float_views: &mut float_views,
                                anchor: anchor_root.map(|root| (root, lines.len())),
                            },
                        ));
                    }
                }
                let fit = LineFit {
                    inline_start: inline_insets.0,
                    width,
                    height,
                    size: line.inline_size() + indent,
                };
                if overflows && let Some(next) = next_float_edge(ctx, top_edge, line_y, Some(fit)) {
                    // Reconsider the uncommitted suffix in the new space,
                    // retaining explicit withdrawals and the fixed prefix.
                    if let Some(first) = first_late {
                        cursor = first.before();
                        tentative.clear();
                        deferred.clear();
                    }
                    y = next;
                    pending = CollapsibleMarginSet::ZERO;
                    moves += 1;
                    moving_below |= line_y < inherited_float_end;
                    assumed_height = 0.0;
                    retries = 0;
                    calls = 0;
                    continue;
                }
                if narrowed {
                    beside = true;
                }
                // The floats of a line that shares leading with the line
                // before still start where that line ends, as in Chromium.
                for float in tentative.drain(..) {
                    ceiling = ceiling.max(commit_fragmented_float(
                        tree,
                        ctx,
                        float,
                        line_y + shared_leading + line.block_start_leading(),
                        geometry,
                        FragmentedFloatOutput {
                            perform,
                            adjoins_top_margin: false,
                            fragmentainer,
                            placements: &mut fragment_box_placements,
                            earliest_float_top: &mut earliest_float_top,
                            oof_candidates: &mut oof_candidates,
                            float_views: &mut float_views,
                            anchor: anchor_root.map(|root| (root, lines.len())),
                        },
                    ));
                }
                withdrawn.clear();
                first_late = None;
                assumed_height = 0.0;
                retries = 0;
                calls = 0;
                moves = 0;
                y = line_y + height;
                previous_end = Some(y);
                shared_leading = 0.0;
                shared_tried = false;
                if holds_marker {
                    if marker_pending.is_some()
                        && let Some(open) = open_block.as_mut()
                    {
                        open.apply_marker_leading(line.block_start_leading());
                    }
                    marker_pending = None;
                }
                candidate_leading = 0.0;
                pending = CollapsibleMarginSet::ZERO;
                token = line.break_token();
                after_forced = line.break_reason() == shodo::BreakReason::Forced;
                // A cleared `<br>` ends this line: the next one starts below
                // the floats it clears (CSS 2.1 9.5.2).
                if line.break_reason() == shodo::BreakReason::Forced
                    && let Some(clear) = cleared_break(&line, &root.cleared_breaks)
                    && let Some(threshold) = ctx.cleared_threshold(clear)
                {
                    y = y.max(threshold - top_edge);
                }
                leading_margin_open = false;
                ctx.commit_strut();
                lines.push(line);
                below |= std::mem::take(&mut moving_below);
                // Floats that did not fit beside the line they are anchored
                // in go at the start of the next line, before it is measured.
                // Placing them any earlier would narrow the line that is
                // still being retried.
                for float in deferred.drain(..) {
                    ceiling = ceiling.max(commit_fragmented_float(
                        tree,
                        ctx,
                        float,
                        y,
                        geometry,
                        FragmentedFloatOutput {
                            perform,
                            adjoins_top_margin: false,
                            fragmentainer,
                            placements: &mut fragment_box_placements,
                            earliest_float_top: &mut earliest_float_top,
                            oof_candidates: &mut oof_candidates,
                            float_views: &mut float_views,
                            anchor: anchor_root.map(|root| (root, lines.len())),
                        },
                    ));
                }
            }
            LineResult::BlockInInline { node, token_after } => {
                previous_end = None;
                first_late = None;
                // Floats anchored before the block and not placed yet go
                // above it: the block starts below the last line.
                // cov:ignore: fragmented block-in-inline float placement is exercised by the ignored flex-float WPT.
                for float in tentative.drain(..).chain(deferred.drain(..)) {
                    ceiling = ceiling.max(commit_fragmented_float(
                        tree,
                        ctx,
                        float,
                        line_y,
                        geometry,
                        FragmentedFloatOutput {
                            perform,
                            adjoins_top_margin: top_margin_escapes && leading_margin_open,
                            fragmentainer,
                            placements: &mut fragment_box_placements,
                            earliest_float_top: &mut earliest_float_top,
                            oof_candidates: &mut oof_candidates,
                            float_views: &mut float_views,
                            anchor: anchor_root.map(|root| (root, lines.len())),
                        },
                    ));
                }
                if let Some((index, edge)) =
                    generated_blocks::token(&root.generated_blocks, node.0, block_cursor)
                {
                    block_cursor = index;
                    match edge {
                        // The root's `::before` has no entry in `block_starts`.
                        generated_blocks::Token::Start(block) => generated_open.push((
                            lines.len(),
                            (block.of_root != Some(raikiri_style::PseudoElem::Before))
                                .then_some(block_starts.len()),
                        )),
                        generated_blocks::Token::End(_) => {
                            let open = generated_open.pop();
                            generated_block_lines
                                .extend(open.map(|(first, _)| (first, lines.len())));
                            if let Some(entry) = open.and_then(|(_, entry)| entry) {
                                block_starts[entry].1 = lines.len();
                            }
                        }
                    }
                    if let generated_blocks::Token::Start(block) = edge {
                        generated_block_starts.push((block_line_starts.len(), lines.len()));
                        if block.of_root != Some(raikiri_style::PseudoElem::Before) {
                            // The margins above a box that starts the
                            // paragraph escape through its top edge.
                            let escapes = top_margin_escapes
                                && leading_margin_open
                                && lines.is_empty()
                                && y == 0.0;
                            let start =
                                (lines.len(), if escapes { y } else { y + pending.resolve() });
                            block_starts.push((start.0, start.0, start.1));
                            match block.of_root {
                                Some(_) => {
                                    first_block_start.get_or_insert(start);
                                }
                                // A descendant's box may come before or after
                                // an out-of-flow box that no block child
                                // precedes, so the start of the next block
                                // does not place that box.
                                None => leading_unordered |= first_block_start.is_none(),
                            }
                        }
                    }
                    // A generated block is laid out along the block axis of
                    // a horizontal root, and of a vertical one when the box
                    // is on its axes.
                    let (generated_blocks::Token::Start(block)
                    | generated_blocks::Token::End(block)) = edge;
                    if horizontal || block.on_root_axes {
                        // The last line of a box whose `text-box-trim` trims
                        // its end is its last formatted line (CSS Inline 3
                        // §4.1), though more of the paragraph follows.
                        if let generated_blocks::Token::End(_) = edge
                            && open_block
                                .as_ref()
                                .is_some_and(|open| open.trims_end_of(lines.len()))
                            && let Some(last) = lines.last_mut()
                        {
                            let end = last.block_offset() + last.block_size();
                            last.trim_text_box_end();
                            y -= end - (last.block_offset() + last.block_size());
                        }
                        let at_start = leading_margin_open
                            && lines.is_empty()
                            && y == 0.0
                            && (top_margin_escapes || ceiling == f32::NEG_INFINITY);
                        let flow = generated_blocks::Flow {
                            y: &mut y,
                            pending: &mut pending,
                            leading_block_margin: &mut leading_block_margin,
                            lines: &lines,
                            ctx,
                            width,
                            content_left: inline_insets.0,
                            top_edge,
                            definite_height: if horizontal {
                                geometry.definite_height
                            } else {
                                geometry.vertical_width
                            },
                            at_start,
                            top_margin_escapes,
                            rtl: root.rtl && horizontal,
                            item_basis: owner.and_then(|owner| {
                                crate::layout::dispatch::generated_box_edge_basis(tree, owner)
                                    .map(|basis| basis.inline)
                            }),
                        };
                        match edge {
                            generated_blocks::Token::Start(block) => {
                                let mut lines_height = |open: &generated_blocks::OpenBlock| {
                                    generated_block_lines_height(
                                        tree,
                                        root,
                                        &atomics,
                                        open,
                                        (token_after, block.end),
                                        width,
                                    )
                                };
                                open_block =
                                    Some(generated_blocks::open(block, flow, &mut lines_height));
                            }
                            generated_blocks::Token::End(block) => {
                                block_cursor += 1;
                                if let Some(open) = open_block.take() {
                                    let placed = generated_blocks::close(block, open, flow);
                                    forced_breaks.extend(block.forced_breaks(
                                        &open,
                                        placed.as_ref(),
                                        lines.len(),
                                    ));
                                    if let Some(placed) = placed {
                                        leading_margin_open = false;
                                        ctx.commit_strut();
                                        placed_blocks.push(placed);
                                    }
                                }
                            }
                        }
                    }
                    token = token_after;
                    after_forced = true;
                    withdrawn.clear();
                    assumed_height = 0.0;
                    retries = 0;
                    moves = 0;
                    calls = 0;
                    continue;
                }
                let starts_paragraph = leading_margin_open
                    && lines.is_empty()
                    && y == 0.0
                    && (top_margin_escapes || ceiling == f32::NEG_INFINITY);
                block_line_starts.push((node.0 as usize, lines.len()));
                if let Some(views) = float_views.as_mut() {
                    views.record(node.0 as usize, ctx);
                }
                // The margins above a block that starts the paragraph escape
                // through its top edge.
                let start = (
                    lines.len(),
                    if top_margin_escapes && starts_paragraph {
                        y
                    } else {
                        y + pending.resolve()
                    },
                );
                block_starts.push((start.0, start.0, start.1));
                first_block_start.get_or_insert(start);
                let mut block = if geometry.blocks_apart
                    && crate::layout::multicol::paragraph_spanners::is_spanner(
                        tree,
                        node.0 as usize,
                    ) {
                    BlockChild::apart(y, pending)
                } else if root.legend == Some(node.0 as usize) {
                    legend_block_child(tree, node.0 as usize, legend_geometry, perform)
                } else {
                    layout_block_child(
                        tree,
                        ctx,
                        node.0 as usize,
                        y,
                        pending,
                        geometry,
                        perform,
                        top_margin_escapes && starts_paragraph,
                        marker_pending,
                    )
                };
                if perform
                    && block.marker.is_some()
                    && let Some(owner) = owner
                {
                    let source = crate::page_projection::text_runs::first_line(
                        tree,
                        tree.style_views.cascade(),
                        node.0 as usize,
                    )
                    .and_then(|line| line.source);
                    super::outside_marker::record_child(
                        tree,
                        owner,
                        node.0 as usize,
                        block.marker_leading,
                        source,
                        block.marker,
                    );
                }
                if block.first_baseline.is_some() {
                    marker_pending = None;
                    candidate_leading = 0.0;
                }
                // The first block with a baseline ahead of every line gives the
                // root its first baseline.
                if lines.is_empty() {
                    leading_block_baseline = leading_block_baseline.or(block.first_baseline);
                }
                oof_candidates.append(&mut block.oof_candidates);
                if starts_paragraph {
                    if let Some(margin) = block.top_margin {
                        leading_block_margin = Some(margin);
                    }
                    leading_margin_open = block.collapses_through;
                }
                block_floats_bottom = block_floats_bottom.max(block.top + block.floats_bottom);
                if !block.collapses_through {
                    ctx.commit_strut();
                }
                let bottom = block.next_y.max(block.top);
                block_boxes.push(super::root::BlockBox {
                    node: node.0 as usize,
                    top: block.top,
                    bottom,
                    end: (block.next_y + block.pending.resolve()).max(bottom),
                    first_baseline: block.first_baseline,
                    last_baseline: block.last_baseline,
                    start: y,
                });
                (y, pending) = (block.next_y, block.pending);
                block_ends.push((node.0 as usize, lines.len(), y + pending.resolve()));
                // A forced page break after the block starts the lines after
                // it on a new page, which the floats before the break do not
                // reach: the lines get clearance past them, as a block after
                // the break does (CSS Fragmentation 3, 3.1).
                // When the block ends with a float that took the break and
                // starts the new page, the lines line up beside that float,
                // below the floats before it only.
                let block_id = node.0 as usize;
                // A float after the break that starts the new page beside an
                // earlier float running on onto it takes the lines along to
                // its top there.
                let line_break_top = tree
                    .context
                    .line_break_floats
                    .get(&block_id)
                    .and_then(|&float| tree.context.float_resumptions.break_top(float));
                let threshold = if let Some(top) = line_break_top {
                    Some(top)
                } else if tree
                    .forced_break_line_clearance
                    .binary_search(&block_id)
                    .is_ok()
                {
                    ctx.cleared_threshold(Clear::Both)
                } else if tree
                    .forced_break_line_float_floor
                    .binary_search(&block_id)
                    .is_ok()
                {
                    ctx.page_start_float_floor()
                } else {
                    None
                };
                if let Some(threshold) = threshold
                    && threshold - top_edge > y + pending.resolve()
                {
                    y = threshold - top_edge;
                    pending = CollapsibleMarginSet::ZERO;
                }
                token = token_after;
                after_forced = true;
                // The call count is kept: every block is one of the root's
                // boxes, so blocks in a row stay within the bound, and a
                // result that does not move past its block ends the loop.
                withdrawn.clear();
                assumed_height = 0.0;
                retries = 0;
                moves = 0;
            }
            LineResult::Done => break,
            other => {
                // Absolutely positioned boxes are not projected, so no
                // other result is expected.
                debug_assert!(false, "unexpected line result: {other:?}");
                break;
            }
        }
    }
    y -= last_gap
        .filter(|&(after_gap, _)| y == after_gap)
        .map_or(0.0, |(_, gap)| gap);
    // The margins below a last block child collapse through the root's
    // bottom edge when nothing separates them from the root's own; otherwise
    // the paragraph contains them.
    if top_margin_escapes && leading_margin_open {
        pending = CollapsibleMarginSet::ZERO;
    }
    let flow_end = y + pending.resolve();
    let escaping_margin = if continuation.is_some() {
        CollapsibleMarginSet::ZERO
    } else if bottom_margin_escapes {
        pending
    } else {
        y += pending.resolve();
        CollapsibleMarginSet::ZERO
    };
    // A float met after the last line still gets a place.
    // cov:ignore: trailing fragmented floats are exercised by the ignored flex-float WPT.
    if continuation.is_none() {
        for float in tentative.drain(..).chain(deferred.drain(..)) {
            commit_fragmented_float(
                tree,
                ctx,
                float,
                y,
                geometry,
                FragmentedFloatOutput {
                    perform,
                    adjoins_top_margin: false,
                    fragmentainer,
                    placements: &mut fragment_box_placements,
                    earliest_float_top: &mut earliest_float_top,
                    oof_candidates: &mut oof_candidates,
                    float_views: &mut float_views,
                    anchor: anchor_root.map(|root| (root, lines.len())),
                },
            );
        }
    }
    // A paragraph that is its own formatting context contains its floats; one
    // that is not leaves them hanging below, and the parent collects them.
    // The context measures from the border-box top, the height from the
    // content-box top, hence the subtraction.
    let height = if local {
        let floats_bottom = ctx.floated_content_height_contribution();
        let own = if floats_bottom.is_finite() {
            y.max(floats_bottom - top_edge)
        } else {
            y
        };
        // The context does not collect what its sub-contexts placed.
        own.max(block_floats_bottom)
    } else {
        y
    };
    // A box still open goes on with the lines it has laid out here.
    let open_block = open_block.map(|open| open.after(lines.len()));
    let next_start = LineStart {
        first: start.first && lines.is_empty(),
        after_forced,
        marker_pending: marker_pending.is_some(),
    };
    // Uniformly removing this prefix preserves the full-width line layout:
    // no inherited float reaches any owned content in the retained suffix.
    let external_float_gap = if horizontal
        && start.first
        && fragmentainer.is_none()
        && block_line_starts.is_empty()
        && generated_block_starts.is_empty()
        && lines
            .first()
            .is_some_and(|line| line.block_offset() >= inherited_float_end)
        && earliest_float_top >= inherited_float_end
    {
        inherited_float_end
    } else {
        0.0
    };
    // A block still open goes on in the next fragmentainer.
    generated_block_lines.extend(
        generated_open
            .into_iter()
            .map(|(first, _)| (first, lines.len())),
    );
    // Most paragraphs keep fewer lines than a vector grows room for.
    lines.shrink_to_fit();
    RunBoxesOutcome {
        lines: IfcLines {
            width,
            height,
            lines: std::sync::Arc::new(lines),
            object_text_prefixes: Default::default(),
            oof_candidates,
            beside_floats: beside,
            below_floats: below,
            external_float_gap,
            discarded_float_gap: 0.0,
            escaping_margin,
            leading_block_margin,
            leading_block_baseline,
            block_line_starts,
            generated_block_starts,
            generated_block_lines,
            first_block_start: first_block_start.filter(|_| !leading_unordered),
            block_starts,
            flow_end,
            clamp_height_cap: None,
            block_ends,
            block_boxes,
            shifts: super::root::LineShifts::default(),
            fragment_box_placements,
            fragmentainer_line_ranges: None,
            unfragmented_tail_column: None,
            placed_blocks,
            forced_breaks,
            line_floats: float_views.map(|views| {
                std::sync::Arc::new(super::flow::LineFloats::new(
                    ctx,
                    views,
                    (inline_insets.0, top_edge),
                    width,
                ))
            }),
        },
        continuation,
        atomic_outputs: atomics.outputs,
        open_block,
        next_start,
    }
}

fn commit_fragmented_float(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    float: TentativeFloat,
    y: f32,
    geometry: FlowGeometry,
    output: FragmentedFloatOutput<'_>,
) -> f32 {
    let FragmentedFloatOutput {
        perform,
        adjoins_top_margin,
        fragmentainer,
        placements,
        earliest_float_top,
        oof_candidates,
        float_views,
        anchor,
    } = output;
    let node = float.node;
    if let Some(anchor) = anchor {
        tree.context.float_anchors.insert(node, anchor);
        tree.context
            .anchored_floats
            .entry(anchor.0)
            .or_default()
            .push(node);
    }
    if let Some(views) = float_views {
        views.record(node, ctx);
    }
    let (top, mut child_candidates) =
        commit_float(tree, ctx, float, y, geometry, perform, adjoins_top_margin);
    *earliest_float_top = earliest_float_top.min(top);
    oof_candidates.append(&mut child_candidates);
    if perform && let Some(fragmentainer) = fragmentainer {
        let layout = tree.nodes[node].layout;
        placements.push(IfcBoxFragment {
            node_id: node,
            fragmentainer,
            rect: crate::fragment::FragmentRect {
                x: layout.location.x,
                y: layout.location.y,
                width: layout.size.width,
                height: layout.size.height,
            },
        });
    }
    top
}

/// The `clear` of the cleared `<br>` that ends `line`, if any.
fn cleared_break(line: &shodo::Line, cleared: &ClearBreakIndex) -> Option<Clear> {
    let node = line.forced_break()?.node.0 as usize;
    #[cfg(all(test, debug_assertions))]
    tests::clear_break_tests::note_probe();
    cleared.get(node)
}

/// Move every box that sits inside relatively positioned inline elements of
/// the paragraph by their offsets: an offset moves the element together with
/// everything inside it (CSS 2.1 9.4.3).
fn offset_boxes_inside_relative_inlines(tree: &mut LayoutSession<'_>, idx: usize, root: &IfcRoot) {
    if root.offsets.is_empty() {
        return;
    }
    // The content of an anonymous cell sits in the cell's owner.
    let owner = tree.ifc_source_owner(idx);
    for b in &root.boxes {
        let (dx, dy) = relative_offset_of(tree, idx, owner, |id| root.relative_offset(id), b.node);
        if dx != 0.0 || dy != 0.0 {
            let mut layout = tree.nodes[b.node].layout;
            layout.location.x += dx;
            layout.location.y += dy;
            tree.set_unrounded_layout(NodeId::from(b.node), &layout);
        }
    }
}

/// How far the relatively positioned inline elements of the paragraph rooted
/// at `idx`, whose inline content is `root`, move the box `node` down: the block offset that
/// `offset_boxes_inside_relative_inlines` added to its location, which only
/// paints it elsewhere.
pub(crate) fn relative_inline_offset_y(
    tree: &LayoutSession<'_>,
    idx: usize,
    root: &IfcRoot,
    node: usize,
) -> f32 {
    let owner = tree.ifc_source_owner(idx);
    relative_offset_of(tree, idx, owner, |id| root.relative_offset(id), node).1
}

/// The offsets of the relatively positioned inline elements that contain
/// `node`, up to the paragraph root `idx` (or `owner`, the source owner of an
/// anonymous cell's content), added up. `offset_of` gives the offset of an
/// element by node id.
fn relative_offset_of(
    tree: &Document,
    idx: usize,
    owner: usize,
    offset_of: impl Fn(usize) -> Option<(f32, f32)>,
    node: usize,
) -> (f32, f32) {
    tree.ancestors(node)
        .take_while(|&id| id != idx && id != owner)
        .filter_map(|id| {
            #[cfg(test)]
            tests::OOF_OFFSET_STEPS.with(|count| count.set(count.get() + 1));
            offset_of(id)
        })
        .fold((0.0, 0.0), |(dx, dy), (x, y)| (dx + x, dy + y))
}

/// The nearest ancestor of `node` inside the paragraph rooted at `idx` (or at
/// `owner`, the source owner of an anonymous cell's content) that is the
/// containing block of `node`: for an absolutely positioned box one that is
/// positioned or establishes the containing block of fixed boxes, for a fixed
/// box the latter only. Only a non-atomic inline element can be one there, as
/// an atomic inline lays its own children out.
pub(crate) fn positioned_inline_ancestor(
    tree: &Document,
    idx: usize,
    owner: usize,
    node: usize,
) -> Option<usize> {
    let fixed = tree.nodes[node].position() == &PositionValue::Fixed;
    tree.ancestors(node)
        .take_while(|&id| id != idx && id != owner)
        .find(|&id| {
            let ancestor = &tree.nodes[id];
            ancestor.display() != DisplayValue::Contents
                && if fixed {
                    ancestor.claims_fixed_oof
                } else {
                    ancestor.claims_absolute_oof || ancestor.position() != &PositionValue::Static
                }
        })
}

/// A line that looks for room below the floats: the start and width of the
/// content box it goes in, its height, and the inline size it needs.
#[derive(Clone, Copy)]
struct LineFit {
    inline_start: f32,
    width: f32,
    height: f32,
    size: f32,
}

/// How many times one line is moved down past floats before it is accepted
/// where it is.
const MAX_LINE_MOVES: usize = 64;

/// The most pixels a line steps down beside shaped floats, looking for room,
/// before it moves to the next float edge instead.
const MAX_SHAPE_STEPS: usize = 4096;

/// How many floats of a line are met in the space each one narrows, before
/// the engine is asked about the space from the same offset for the floats
/// that follow: a few floats cost as many scans of the line, and many floats
/// would cost a scan each.
const HELD_AFTER_FLOATS: usize = 4;

/// Whether a float with `clear` is moved below a float on the `side`.
fn clears(clear: Clear, side: FloatDirection) -> bool {
    matches!(
        (clear, side),
        (Clear::Both, _)
            | (Clear::Left, FloatDirection::Left)
            | (Clear::Right, FloatDirection::Right)
    )
}

/// The next block offset below `y` (both from the content-box top) where the
/// floats beside a line change: the start of the next float segment, else the
/// bottom of the floats, or the end of a band below a float that lines are
/// broken against when that comes first. `None` when neither is beside `y`.
fn next_float_edge(
    ctx: &BlockContext<'_>,
    top_edge: f32,
    y: f32,
    line: Option<LineFit>,
) -> Option<f32> {
    let at = top_edge + y;
    let float_edge = ctx
        .find_content_slot(at, Clear::None, None)
        .segment_id
        .and_then(|segment| {
            let next = ctx.find_content_slot(at, Clear::None, Some(segment));
            if next.segment_id.is_some() && next.y > at {
                Some(next.y)
            } else {
                ctx.cleared_threshold(Clear::Both)
            }
        });
    // Beside a float with a shape the room changes along its float area, so
    // a line that does not fit moves down a pixel at a time, to where it
    // fits or the shapes end. Floats fit against margin boxes, so a float
    // (no `line`) moves to the next float edge only. The search is bounded:
    // past `MAX_SHAPE_STEPS` pixels, or where a pixel no longer moves an
    // `f32`, the line moves to the next float edge instead.
    let shaped = line.and_then(|line| {
        ctx.shaped_line_edges(at, 0.0)?;
        let limit = float_edge.unwrap_or(f32::INFINITY);
        let mut next = at + 1.0;
        let mut steps = 0;
        while next < limit
            && ctx.shaped_line_edges(next, line.height).is_some()
            && line_space(
                ctx,
                line.inline_start,
                top_edge,
                line.width,
                next - top_edge,
                line.height,
            )
            .inline_size
                < line.size
        {
            steps += 1;
            if steps == MAX_SHAPE_STEPS || next + 1.0 == next {
                return None;
            }
            next += 1.0;
        }
        Some(next)
    });
    // The bands below floats that lines are broken against end where those
    // floats end on the page after; a line moves past them as well.
    [float_edge, shaped, ctx.next_line_extension_end(at)]
        .into_iter()
        .flatten()
        .filter(|&edge| edge > at)
        .min_by(f32::total_cmp)
        .map(|edge| edge - top_edge)
}

/// The space of a line of the generated block `open`, if one is open, set
/// in by its inline-side edges.
fn narrow_to_block(
    space: LineSpace,
    open: Option<&generated_blocks::OpenBlock>,
    width: f32,
) -> LineSpace {
    open.map_or(space, |open| open.narrow(space, width))
}

/// Whether floats take room from `space`, the space of a line of the
/// generated block `open` if one is open: it is narrower than the line would
/// be with no float beside it.
fn narrowed_by_floats(
    space: LineSpace,
    open: Option<&generated_blocks::OpenBlock>,
    width: f32,
) -> bool {
    let room = narrow_to_block(
        LineSpace {
            inline_start: 0.0,
            inline_size: width,
        },
        open,
        width,
    );
    // A space that differs from the room only by float rounding of the
    // same width is not narrowed.
    space.inline_size < room.inline_size - NARROWING_SLACK
}

/// The least amount, in CSS pixels, by which floats must narrow a line for
/// [`narrowed_by_floats`] to count it.
const NARROWING_SLACK: f32 = 0.001;

/// The most lines the lines of a generated block are measured over: more than
/// any paragraph has, so that only an engine that stops advancing reaches it.
const MAX_MEASURED_LINES: usize = 1 << 16;

/// The block size of the lines of the generated block `open`, laid out on
/// their own in a paragraph `width` wide: from the token `after` its start
/// token to its end token `end`, in the space its lines take in the line
/// loop. `None` when anything but its lines is met on the way, as the box
/// then depends on more than its own width.
fn generated_block_lines_height(
    tree: &mut LayoutSession<'_>,
    root: &IfcRoot,
    atomics: &AtomicMeasure,
    open: &generated_blocks::OpenBlock,
    (after, end): (BreakToken, u64),
    width: f32,
) -> Option<f32> {
    let space = open.narrow(
        LineSpace {
            inline_start: 0.0,
            inline_size: width,
        },
        width,
    );
    let constraint = line_constraint(root, width, space, true);
    let mut token = after;
    let mut count = 0;
    let mut height = 0.0;
    let mut previous: Option<shodo::Line> = None;
    (0..MAX_MEASURED_LINES)
        .find_map(|_| {
            let (options, _) = open.line_options(count);
            let options = with_group_align(options, &root.options);
            let result = with_state(tree, |state| {
                #[cfg(feature = "rendering-diagnostics")]
                crate::rendering_diagnostics::record(|work| work.line_calls += 1);
                root.line_paragraph.next_line(
                    &mut state.layout_cx,
                    token,
                    &options,
                    &constraint,
                    &atomics.sizes,
                )
            });
            match result {
                Some(LineResult::Line(line)) => {
                    token = line.break_token();
                    if !is_empty_closure(tree, root, &line, width) {
                        let shared = previous.as_ref().map_or(0.0, |previous| {
                            super::flow::annotation_borrow(previous, &line, root.writing_mode)
                        });
                        height += line.block_size() - shared;
                        count += 1;
                        previous = Some(line);
                    }
                    None
                }
                other => Some(
                    matches!(other, Some(LineResult::BlockInInline { node, .. }) if node.0 == end)
                        .then_some(height),
                ),
            }
        })
        .flatten()
}

/// The constraint of a line in `space` of a paragraph `width` wide. The lines
/// of a generated block (`in_block`) wider than the paragraph run out past
/// its content box, which the physical insets cannot say: their start is
/// given as a negative offset instead, which sets the line out before the
/// content box at its full width.
fn line_constraint(
    root: &IfcRoot,
    width: f32,
    space: LineSpace,
    in_block: bool,
) -> LineConstraint<'_> {
    let right_inset = width - space.inline_start - space.inline_size;
    let direction = if root.rtl {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let mut constraint = LineConstraint::from_physical_insets(
        width,
        space.inline_start,
        right_inset.max(0.0),
        root.writing_mode,
        direction,
    );
    if in_block {
        let (x, y) = shodo::geometry::PhysicalConverter::new(
            root.writing_mode,
            direction,
            shodo::geometry::PhysicalSize::default(),
        )
        .vector(1.0, 0.0);
        constraint.inline_start_offset = if x < 0.0 || y < 0.0 {
            right_inset
        } else {
            space.inline_start
        };
        constraint.available_inline_size = space.inline_size;
    }
    constraint
}

/// `line_options` with the group alignment of the paragraph's `options`: it
/// pads every line of the root, generated blocks' lines included.
fn with_group_align(mut line_options: LineOptions, options: &LineOptions) -> LineOptions {
    if options.text_group_align != TextGroupAlign::None {
        line_options.text_group_align = options.text_group_align;
        line_options.group_padding = options.group_padding;
    }
    line_options
}

/// Whether `line` is the empty line around an inline closure that sits next
/// to a block: it has no content, no height, and does not end in a forced
/// break. In a horizontal root a line of inline boxes none of which has a
/// margin, padding or border on its left or right is empty as well when shodo
/// keeps it only for the vertical padding or border of a box on it: shodo
/// counts those edges as painted content, while only an edge along the line
/// makes a line box in Chromium. Text without a visible glyph, such as a hidden
/// soft hyphen, keeps its line.
fn is_empty_closure(
    tree: &LayoutSession<'_>,
    root: &IfcRoot,
    line: &shodo::Line,
    basis: f32,
) -> bool {
    if line.break_reason() == shodo::BreakReason::Forced {
        return false;
    }
    if line.is_empty() && line.block_size() == 0.0 {
        return true;
    }
    if root.writing_mode != WritingMode::HorizontalTb || holds_unseen_text(line) {
        return false;
    }
    let mut vertical_edge = false;
    let only_boxes = line.fragments().all(|fragment| match fragment {
        shodo::Fragment::InlineBox(piece) => {
            let node = piece.node.0 as usize;
            vertical_edge |= has_edge_across_the_line(tree, node);
            !has_edge_along_the_line(tree, node, basis)
        }
        // An out-of-flow box takes no room on the line.
        shodo::Fragment::OutOfFlowAnchor(_) => true,
        _ => false,
    });
    only_boxes && vertical_edge
}

/// Whether the text of `line` has a character that makes no glyph, such as a
/// hidden soft hyphen. It is text all the same and keeps the line: shodo has
/// no fragment for it, so the fragments of the line say nothing. An anchor of
/// an out-of-flow box stands in the text as U+FFFC and is not such a
/// character.
fn holds_unseen_text(line: &shodo::Line) -> bool {
    line.text()
        .get(line.text_range())
        .is_some_and(|text| text.chars().any(|c| c != '\u{fffc}'))
}

/// Whether the inline box `node` has a padding or border on its top or bottom
/// side, as authored: the style view of an inline box reads none.
fn has_edge_across_the_line(tree: &LayoutSession<'_>, node: usize) -> bool {
    if crate::generated_content::generated_origin(node).is_some() {
        return false;
    }
    let cv = &tree.style_views.cascade().computed[node];
    let padded = |padding: &raikiri_style::ComputedPadding| !matches!(padding, raikiri_style::ComputedPadding::Linear(raikiri_style::ComputedLengthPercentageOrCalc::Px(px)) if *px == 0.0);
    padded(&cv.padding.top)
        || padded(&cv.padding.bottom)
        || cv.border.top.width().px() != 0.0
        || cv.border.bottom.width().px() != 0.0
}

/// Whether the inline box `node` has a margin, padding or border on its left
/// or right side, each one on its own: negative margins can cancel a padding
/// or border along the line, so their sum would not say. A box generated for
/// a pseudo-element counts as having one.
fn has_edge_along_the_line(tree: &LayoutSession<'_>, node: usize, basis: f32) -> bool {
    if crate::generated_content::generated_origin(node).is_some() {
        return true;
    }
    let style = tree.physical_style(node);
    let margin = resolved_margins(tree, node, basis);
    let padding = style.padding().resolve_or_zero(Some(basis));
    let border = style.border().resolve_or_zero(Some(basis));
    [
        margin.left,
        margin.right,
        padding.left,
        padding.right,
        border.left,
        border.right,
    ]
    .iter()
    .any(|&edge| edge != 0.0)
}

/// Whether the page walk moved the float `node` whole to a page below the
/// line at `line_top`, so the line takes its space without it.
fn pushed_below_line(tree: &LayoutSession<'_>, node: usize, line_top: f32) -> bool {
    tree.context
        .float_resumptions
        .pushed_float_top(node)
        .is_some_and(|top| top > line_top + 0.01)
}

/// Take the tentative floats off the space of a line. `base` is the space
/// the placed floats leave a line, `boxes` the space their margin boxes
/// leave, where the tentative floats go: each goes to the start of the
/// space (a left float, or a right float when the floats are placed
/// `from_bottom`) or to its end, beside the ones before it, and the line
/// starts or ends no closer to it than its float area reaches.
fn shorten(
    base: LineSpace,
    boxes: LineSpace,
    tentative: &[TentativeFloat],
    from_bottom: bool,
    height: Option<f32>,
) -> LineSpace {
    let mut start = base.inline_start;
    let mut end = base.inline_start + base.inline_size;
    let mut box_start = boxes.inline_start;
    let mut box_end = boxes.inline_start + boxes.inline_size;
    for float in tentative {
        let width = float.margin_box.width;
        let at_start = (float.direction == FloatDirection::Left) != from_bottom;
        // How far into its margin box, from its outer side, the float takes
        // room: its float area beside a line of `height`, which starts at
        // the float's top (CSS Shapes 1 §3), or its margin box without a
        // height. A shape that misses the line takes none of it.
        let shape = float.shape.as_ref().zip(height);
        let taken = match shape {
            None => Some(width),
            Some((shape, height)) => {
                // Rounded away from the float to whole pixels, as the edges
                // of placed floats are.
                let slack = crate::layout::taffy_adapter::SNAP_SLACK;
                shape
                    .inline_edge(0.0, height, float.direction)
                    .map(|edge| match float.direction {
                        FloatDirection::Left => (edge - slack).ceil(),
                        FloatDirection::Right => width - (edge + slack).floor(),
                    })
            }
        };
        // Line spaces run from the top of a vertical root, and the line-left
        // edge a left float goes to is the bottom when `from_bottom`.
        if at_start {
            if let Some(taken) = taken {
                start = start.max(box_start + taken);
            }
            box_start += width;
        } else {
            if let Some(taken) = taken {
                end = end.min(box_end - taken);
            }
            box_end -= width;
        }
    }
    LineSpace {
        inline_start: start,
        inline_size: (end - start).max(0.0),
    }
}

/// The space the margin boxes of the placed floats leave a line of `height`
/// at `y`, where `base` is the space their float areas leave it: the same
/// unless a float has a shape. `content` is the inline start, block start and
/// width of the root's content box.
fn box_space_base(
    ctx: &BlockContext<'_>,
    base: LineSpace,
    content: (f32, f32, f32),
    y: f32,
    height: f32,
    from_bottom: bool,
) -> LineSpace {
    if !ctx.has_float_shapes() {
        return base;
    }
    let (inline_start, block_start, width) = content;
    from_line_left(
        space_beside_floats(ctx, inline_start, block_start, width, y, height, false),
        from_bottom,
        width,
    )
}

/// `space`, measured from the line-left edge that floats are placed from, on
/// the axis the engine lays lines out on: from the top of a vertical root.
/// The two differ in a root whose line-left is its bottom (`from_bottom`).
fn from_line_left(space: LineSpace, from_bottom: bool, width: f32) -> LineSpace {
    if from_bottom {
        LineSpace {
            inline_start: width - space.inline_start - space.inline_size,
            inline_size: space.inline_size,
        }
    } else {
        space
    }
}

/// Margins of `node` resolved against `basis`, the root's content width; `auto`
/// is zero.
fn resolved_margins(tree: &LayoutSession<'_>, node: usize, basis: f32) -> Edges<f32> {
    tree.physical_style(node)
        .margin()
        .map(|margin| margin.resolve(Some(basis)).unwrap_or(0.0))
}

/// Lay a child of the root out the way taffy's block algorithm lays out a
/// float: no known size but `known_width` and `known_height`, the root's
/// content width as the percentage basis, and `available` as the room it may
/// take. It is also how an atomic inline is sized: shrink-to-fit within the
/// line's content width. Percentage heights resolve against `height_basis`,
/// the root's definite content height, and behave as `auto` without one. A
/// vertical root passes its inline extent as the basis, which its children's
/// edges take their percentages of, and the width its children's own width
/// percentage resolves to as `known_width`.
fn perform_box_layout(
    tree: &mut LayoutSession<'_>,
    node: usize,
    basis: f32,
    height_basis: Option<f32>,
    known: Size<Option<f32>>,
    width_is_definite: bool,
    available: Size<AvailableSpace>,
) -> LayoutOutput {
    // What taffy's `perform_child_layout` does; that helper is private to
    // taffy.
    tree.compute_child_layout(
        NodeId::from(node),
        LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: known,
            known_dimensions_are_definite: Size {
                width: width_is_definite,
                height: true,
            },
            parent_size: Size {
                width: Some(basis),
                height: height_basis,
            },
            available_space: available,
            // The box establishes a new block formatting context: its margins
            // do not collapse with its children's.
            vertical_margins_are_collapsible: Line::FALSE,
        },
    )
}

/// What a float or an atomic inline of the root is laid out with.
struct ChildFit {
    /// The room it is offered.
    space: Size<AvailableSpace>,
    /// The width it is given outright.
    known_width: Option<f32>,
    /// Whether that width is a size the content of the box does not decide, so
    /// that the percentages inside it may refer to it. The `min-content` or
    /// `max-content` width of a vertical box is its block size, which those
    /// keywords leave to the content, as they do for the height of a
    /// horizontal one.
    known_width_is_definite: bool,
    /// The height it is given outright: what `height: stretch` fills.
    known_height: Option<f32>,
    /// The percentage widths of the box that are replaced by what they stand
    /// for, as a layout of its own.
    widths: WidthOverrides,
}

/// Work out how `node`, a float or an atomic inline of the root `geometry`
/// describes, is fitted to it. `margin` holds its margins resolved against the
/// root's inline extent.
fn fit_child(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: &FlowGeometry,
    vertical: bool,
    margin: Edges<f32>,
) -> ChildFit {
    // Only a child that lays out on the axes of a vertical paragraph is
    // offered the paragraph's inline extent as its height; an orthogonal one
    // is offered the root's width.
    let along_height =
        vertical && crate::layout::dispatch::used_writing_mode(tree, node).is_vertical();
    let orthogonal = vertical && !along_height;
    let inline_margins = if along_height {
        margin.top + margin.bottom
    } else {
        margin.left + margin.right
    };
    let available = (geometry.width - inline_margins).max(0.0);
    // A child that lays out across a vertical paragraph's lines fits the
    // root's physical width. The page area within the root's `max-width`
    // stands in for it while the content of the root decides it, as the
    // initial containing block does for an orthogonal flow (CSS Writing
    // Modes 4 §7.3.1).
    // The root's physical width, the basis for the percentages of the child's
    // own width in a vertical paragraph.
    let width_basis = geometry.vertical_width.or_else(|| {
        orthogonal
            .then(|| open_width_room(tree, geometry.width_cap))
            .flatten()
    });
    // The room along the line is the room along the paragraph's inline axis,
    // the physical height of a vertical one.
    let room = AvailableSpace::Definite(available);
    let space = if along_height {
        Size {
            width: AvailableSpace::MaxContent,
            height: room,
        }
    } else if orthogonal {
        Size {
            width: width_basis.map_or(AvailableSpace::MaxContent, |width| {
                AvailableSpace::Definite((width - inline_margins).max(0.0))
            }),
            height: AvailableSpace::MaxContent,
        }
    } else {
        // A vertical box in a horizontal paragraph is an orthogonal flow, whose
        // height is the room it fits.
        Size {
            width: room,
            height: orthogonal_room(
                tree,
                node,
                margin,
                geometry.definite_height,
                geometry.height_cap,
            )
            .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        }
    };
    // A vertical paragraph's inline extent is the box's height, so its
    // percentages of the width resolve against the containing block's physical
    // width, while the edges' percentages stay with the inline extent (CSS
    // Writing Modes 4 §7.2). A box is given one basis for both, so the width is
    // resolved here, and the limits are replaced by lengths below. A width that
    // the content of the root decides is no basis: the percentages of a box laid
    // out on the same axes behave as `auto` and as no limit then.
    let known_width = if vertical {
        width_basis.and_then(|physical_width| {
            known_atomic_width(tree, node, physical_width, geometry.width)
        })
    } else if crate::layout::dispatch::vertical_ratio_width::width_follows_ratio(tree, node) {
        // The width of a vertical box is its block size, where an intrinsic
        // keyword behaves as `auto` (CSS Sizing 3 §3.1): the preferred aspect
        // ratio gives it from the height.
        None
    } else {
        keyword_width(tree, node, geometry, available)
    };
    let known_width_is_definite =
        vertical || !crate::layout::dispatch::used_writing_mode(tree, node).is_vertical();
    let widths = if vertical {
        percentage_width_overrides(tree, node, width_basis)
    } else {
        WidthOverrides::default()
    };
    // `height: stretch` fills the definite content height of the root, less
    // the margins: those of a float or an atomic inline never escape it (CSS
    // Sizing 4 §5.1).
    let known_height = geometry
        .definite_height
        .filter(|_| {
            !vertical
                && matches!(
                    tree.physical_style(node).size().height.expand(),
                    ExpandedDimension::Stretch
                )
        })
        .map(|room| (room - margin.top - margin.bottom).max(0.0));
    ChildFit {
        space,
        known_width,
        known_width_is_definite,
        known_height,
        widths,
    }
}

/// Lay `node` out as `fit` says. Its edges keep the root's inline extent as
/// their percentage basis, which a single basis for both would take away from
/// a box whose percentage widths stand aside, so those are what is set aside.
fn layout_child(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: &FlowGeometry,
    height_basis: Option<f32>,
    fit: ChildFit,
) -> LayoutOutput {
    let ChildFit {
        space,
        known_width,
        known_width_is_definite,
        known_height,
        widths,
    } = fit;
    let known = Size {
        width: known_width,
        height: known_height,
    };
    let layout = |tree: &mut LayoutSession<'_>| {
        perform_box_layout(
            tree,
            node,
            geometry.width,
            height_basis,
            known,
            known_width_is_definite,
            space,
        )
    };
    let WidthOverrides { entries, variant } = widths;
    if entries.is_empty() {
        if variant.is_some() {
            tree.note_base_variant(node);
        }
        layout(tree)
    } else {
        let key = tree.nodes.box_key(node).expect("live box");
        let variant = variant.expect("replaced widths are percentages of the box");
        // The box is laid out again for every width its parent tries, which
        // would take time exponential in the depth of a chain of such boxes if
        // each layout threw the others away.
        tree.with_style_variant(
            node,
            variant,
            entries.into_iter().map(|entry| (key, entry)).collect(),
            layout,
        )
    }
}

/// The height the percentage heights of a float or an atomic inline of the
/// root resolve against. The height of a vertical paragraph is its inline
/// extent, definite once the lines are broken in it; a horizontal one has
/// its definite content height, if it has one.
fn child_height_basis(geometry: &FlowGeometry, vertical: bool) -> Option<f32> {
    if vertical {
        Some(geometry.width)
    } else {
        geometry.definite_height
    }
}

/// The text indent the line begins with: the first line is indented, and with
/// `each-line` a line after a forced break; a hanging indent is on every other
/// line instead (CSS Text 3 §8.1).
fn line_indent(options: &LineOptions, first_line: bool, after_forced: bool) -> f32 {
    let indent = options.text_indent;
    if (first_line || (indent.each_line && after_forced)) != indent.hanging {
        indent.length
    } else {
        0.0
    }
}

/// Lay a float out the way the block algorithm does: resolve its margins
/// against the container, then give it the room that is left.
fn measure_float(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: FlowGeometry,
) -> TentativeFloat {
    let margin = resolved_margins(tree, node, geometry.width);
    let vertical = geometry.axes.writing_mode() != WritingMode::HorizontalTb;
    let (inline_margin, block_margin) = if vertical {
        (margin.top + margin.bottom, margin.left + margin.right)
    } else {
        (margin.left + margin.right, margin.top + margin.bottom)
    };
    let fit = fit_child(tree, node, &geometry, vertical, margin);
    let output = layout_child(
        tree,
        node,
        &geometry,
        child_height_basis(&geometry, vertical),
        fit,
    );
    let style = tree.physical_style(node);
    let output_size = shodo::geometry::PhysicalSize {
        width: output.size.width,
        height: output.size.height,
    };
    let margin_box = Size {
        width: geometry.axes.inline_extent(output_size) + inline_margin,
        height: geometry.axes.block_extent(output_size) + block_margin,
    };
    let right_to_left = match geometry.axes.writing_mode() {
        WritingMode::HorizontalTb => None,
        WritingMode::VerticalRl | WritingMode::SidewaysRl => Some(true),
        _ => Some(false),
    };
    let axes = match right_to_left {
        None => Some(FlowAxes::Physical),
        Some(right_to_left) => geometry.swapped_floats.then_some(FlowAxes::Swapped {
            right_to_left,
            // The lines of a `sideways-lr` paragraph and its floats measure
            // their inline offsets from the line-left edge, the bottom.
            from_bottom: geometry.axes.writing_mode() == WritingMode::SidewaysLr,
        }),
    };
    let shape = axes
        .and_then(|axes| {
            crate::layout::float_shape::FloatShape::in_flow(
                tree.style_views.cascade(),
                &*tree.document,
                node,
                &crate::layout::float_shape::FloatBoxes {
                    size: (
                        output_size.width + margin.left + margin.right,
                        output_size.height + margin.top + margin.bottom,
                    ),
                    margin,
                    containing_width: geometry.width,
                },
                axes,
            )
        })
        .map(std::sync::Arc::new);
    TentativeFloat {
        node,
        shape,
        // The projection accepts only left and right floats.
        direction: FloatDirection::from_float(style.float()).unwrap_or(FloatDirection::Left),
        clear: style.clear(),
        margin_box,
        margin,
        output,
        late: false,
    }
}

/// Sizes the paragraph needs for its atomic inlines, and the layouts to store
/// once the lines are final.
pub(crate) struct AtomicMeasure {
    pub(crate) sizes: AtomicSizes,
    pub(crate) outputs: Vec<(usize, LayoutOutput)>,
}

/// Measure every atomic inline of the root at the paragraph's content width.
///
/// Each atomic is laid out as a node of its own, so this runs outside the
/// engine state scope: an atomic may hold another ifc root.
pub(crate) fn measure_atomics(
    tree: &mut LayoutSession<'_>,
    root: &IfcRoot,
    geometry: FlowGeometry,
) -> AtomicMeasure {
    let mut sizes = AtomicSizes::new();
    for &(id, size) in root.marker_atomic.iter().chain(&root.generated_atomics) {
        sizes.insert(id, size);
    }
    // The containing block's physical size: a vertical root's inline size is
    // its height, and its width is its block extent.
    let vertical = root.writing_mode != WritingMode::HorizontalTb;
    let containing = if vertical {
        (geometry.vertical_width, Some(geometry.width))
    } else {
        (Some(geometry.width), geometry.definite_height)
    };
    for generated in root.generated_boxes.iter() {
        sizes.insert(
            shodo::node::NodeId(generated.id),
            generated.size(
                Some(geometry.width),
                containing,
                root.writing_mode,
                root.rtl,
            ),
        );
    }
    let height_basis = child_height_basis(&geometry, vertical);
    let mut outputs = Vec::new();
    for b in root.boxes.iter().filter(|b| b.kind == IfcBoxKind::Atomic) {
        let node = b.node;
        // A child's margins and padding resolve their percentages against the
        // paragraph's inline extent (CSS 2.1 8.3).
        let margin = resolved_margins(tree, node, geometry.width);
        let fit = fit_child(tree, node, &geometry, vertical, margin);
        let output = layout_child(tree, node, &geometry, height_basis, fit);
        let id = shodo::node::NodeId(node as u64);
        // Only the alphabetic baseline is supplied. shodo measures it from
        // the margin box's line-over edge and falls back to the margin box's
        // line-under edge when there is none (CSS 2.1 10.8.1).
        let baseline = match root.line_paragraph.required_baseline(id) {
            Some(shodo::geometry::BaselineKind::Alphabetic) | None => {
                atomic_baseline(tree, node, &output, geometry.width).and_then(|from_start| {
                    baseline_from_line_over(
                        root.writing_mode,
                        crate::layout::dispatch::used_writing_mode(tree, node),
                        output.size.width,
                        margin,
                        from_start,
                    )
                })
            }
            Some(_) => None,
        };
        // shodo rounds every supplied length to 1/64 px on its own, so the
        // margins and the border box would round separately and the margin
        // box could grow past what the sizes add up to (two halves of a line
        // no longer fitting it). Round the margin box as a whole and give the
        // border box what is left after the rounded margins.
        let snap = |value: f32| (value * 64.0).round() / 64.0;
        // The lines of a vertical paragraph run along the box's height. A
        // horizontal paragraph takes the line-left margin as the inline-start
        // one whatever its direction.
        let (inline_size, block_size, margins) = logical_box(
            (output.size.width, output.size.height),
            (margin.top, margin.right, margin.bottom, margin.left),
            root.writing_mode,
            root.rtl && root.writing_mode != WritingMode::HorizontalTb,
        );
        let outer = snap(inline_size + margins.inline_start + margins.inline_end);
        let inline_size = (outer - snap(margins.inline_start) - snap(margins.inline_end)).max(0.0);
        sizes.insert(
            id,
            AtomicSize {
                inline_size,
                block_size,
                baseline,
                margins,
            },
        );
        outputs.push((node, output));
    }
    AtomicMeasure { sizes, outputs }
}

/// The width of the page area, which stands in for the physical width of a
/// vertical paragraph while the content of the paragraph decides it, as the
/// initial containing block does for an orthogonal flow (CSS Writing Modes 4
/// §7.3.1).
fn page_area_width(tree: &LayoutSession<'_>) -> Option<f32> {
    tree.fixed_page_area
        .map(|(width, _)| width)
        .filter(|width| *width > 0.0)
}

/// The height of the page area, which stands in for the room along its height
/// that a vertical box in a horizontal paragraph or block container is offered
/// while nothing sets one, as the initial containing block does for an
/// orthogonal flow (CSS Writing Modes 4 §7.3.1).
pub(crate) fn page_area_height(tree: &LayoutSession<'_>) -> Option<f32> {
    tree.fixed_page_area
        .map(|(_, height)| height)
        .filter(|height| *height > 0.0)
}

/// The most height that the content box of the horizontal container
/// `container` gives a vertical box in it, when its `max-height` is a length:
/// that length raised to its `min-height`, less the padding and border of the
/// container where the limits are measured to the border box.
///
/// A percentage limit is no limit while the height of the container is open.
/// A border-box limit is dropped whole when the padding above or below the
/// container is or holds a percentage (`10%`, `calc(10% + 5px)`, also `0%`),
/// whatever it comes to: a browser cannot take such a padding off the limit
/// and the vertical box fits the page area. Only the padding above and below
/// counts; the padding on the left and right, and any padding of a
/// content-box limit, leave the limit as it is.
///
/// A table cell laid out at its final width has no `max-height` in its style,
/// so the cap the table recorded for it stands in for the limit.
pub(crate) fn max_height_cap(tree: &LayoutSession<'_>, container: usize) -> Option<f32> {
    let style = tree.physical_style(container);
    let Some(max) = style.max_size().height.maybe_resolve(None::<f32>) else {
        return tree
            .context
            .table_cell_max_height_caps
            .iter()
            .rev()
            .find_map(|&(cell, cap)| (cell == container).then_some(cap));
    };
    let min = style
        .min_size()
        .height
        .maybe_resolve(None::<f32>)
        .unwrap_or(0.0);
    let edges = if style.box_sizing() == BoxSizing::ContentBox {
        0.0
    } else {
        let padding = style.padding();
        let border = style.border().resolve_or_zero(None::<f32>);
        padding.top.maybe_resolve(None::<f32>)?
            + padding.bottom.maybe_resolve(None::<f32>)?
            + border.top
            + border.bottom
    };
    Some((max.max(min) - edges).max(0.0))
}

/// The most width that the content box of the vertical container `container`
/// gives a horizontal box in it, when its `max-width` is a length: that length
/// raised to its `min-width`, less the padding and border of the container
/// where the limits are measured to the border box; the counterpart of
/// [`max_height_cap`] along the other axis.
pub(crate) fn max_width_cap(tree: &LayoutSession<'_>, container: usize) -> Option<f32> {
    let style = tree.physical_style(container);
    let max = style.max_size().width.maybe_resolve(None::<f32>)?;
    let min = style
        .min_size()
        .width
        .maybe_resolve(None::<f32>)
        .unwrap_or(0.0);
    let edges = if style.box_sizing() == BoxSizing::ContentBox {
        0.0
    } else {
        let padding = style.padding();
        let border = style.border().resolve_or_zero(None::<f32>);
        padding.left.maybe_resolve(None::<f32>)?
            + padding.right.maybe_resolve(None::<f32>)?
            + border.left
            + border.right
    };
    Some((max.max(min) - edges).max(0.0))
}

/// The content height that the table cell `container` offers a vertical box
/// in it as definite, when the cell states a length `height` (see
/// `layout_cell_contents` in [`crate::layout::table`]).
pub(crate) fn table_cell_orthogonal_room(
    tree: &LayoutSession<'_>,
    container: usize,
) -> Option<f32> {
    tree.context
        .table_cell_orthogonal_rooms
        .iter()
        .rev()
        .find_map(|&(cell, room)| (cell == container).then_some(room))
}

/// The room that a cell which states a height gives `node`, an inline-level
/// box of its paragraph held through inline boxes only: `Some(Some(room))`
/// with [`table_cell_orthogonal_room`], and `Some(None)` when the content
/// sits beside an in-flow block of the cell, in an anonymous block whose
/// height is open. `None` when no such cell holds the box.
fn table_cell_room_of_box(tree: &LayoutSession<'_>, node: usize) -> Option<Option<f32>> {
    if tree.context.table_cell_orthogonal_rooms.is_empty() {
        return None;
    }
    let mut parent = tree.taffy_parent_of(node)?;
    while matches!(
        tree.nodes[parent].display(),
        DisplayValue::Inline | DisplayValue::Contents
    ) {
        parent = tree.taffy_parent_of(parent)?;
    }
    let room = table_cell_orthogonal_room(tree, parent)?;
    // Inline content beside an in-flow block of the cell sits in an anonymous
    // block of its own. The children of a `display: contents` element take
    // part as the element's siblings.
    let children_of = |node: usize| {
        tree.ifc_layout_node(node)
            .map(|node| node.children.clone())
            .unwrap_or_default()
    };
    let mut pending = children_of(parent);
    let mut beside_a_block = false;
    while let Some(child) = pending.pop() {
        let display = tree.nodes[child].display();
        if display == DisplayValue::Contents {
            pending.extend(children_of(child));
            continue;
        }
        beside_a_block |= (matches!(
            display,
            DisplayValue::Block
                | DisplayValue::FlowRoot
                | DisplayValue::ListItem
                | DisplayValue::Table
        ) || display.is_block_flex_or_grid_container())
            && tree.nodes[child].layout_position() != Position::Absolute
            && !tree.physical_style(child).float().is_floated();
    }
    Some((!beside_a_block).then_some(room))
}

/// The room along its height that a vertical box in a horizontal container is
/// offered while the height of the container is open: the height of the page
/// area within `cap`, the most that the container allows, or the one of them
/// there is. `None` when there is neither, and the lines have no height to
/// fit.
pub(crate) fn open_height_room(tree: &LayoutSession<'_>, cap: Option<f32>) -> Option<f32> {
    [page_area_height(tree), cap]
        .into_iter()
        .flatten()
        .reduce(f32::min)
}

/// The room along its width that a horizontal box in a vertical container is
/// offered while the width of the container is open: the width of the page
/// area within `cap`, the most that the container allows (CSS Writing Modes 4
/// §7.3.1). `None` without a page area.
pub(crate) fn open_width_room(tree: &LayoutSession<'_>, cap: Option<f32>) -> Option<f32> {
    let page_width = page_area_width(tree)?;
    Some(cap.map_or(page_width, |cap| cap.min(page_width)))
}

/// The room along its height that `node`, a float or an atomic inline of a
/// horizontal paragraph, is offered when it is vertical: the paragraph's
/// `definite_height` or else the open room of its height
/// ([`open_height_room`], with the paragraph's `height_cap`), less the margins
/// of the box. `None` for a horizontal box, which lays out on the axes of the
/// paragraph.
fn orthogonal_room(
    tree: &LayoutSession<'_>,
    node: usize,
    margin: Edges<f32>,
    definite_height: Option<f32>,
    height_cap: Option<f32>,
) -> Option<f32> {
    crate::layout::dispatch::used_writing_mode(tree, node)
        .is_vertical()
        .then(|| match table_cell_room_of_box(tree, node) {
            Some(Some(room)) => Some(room),
            Some(None) => open_height_room(tree, height_cap),
            None => definite_height.or_else(|| open_height_room(tree, height_cap)),
        })
        .flatten()
        .map(|height| (height - margin.top - margin.bottom).max(0.0))
}

/// How wide a float or an atomic inline `node` of a vertical paragraph is
/// measured across its lines, when its height, the extent it takes along them,
/// is what is wanted. A box that lays out on the paragraph's axes keeps its
/// max-content width. A horizontal one fits the width of the paragraph (the
/// page area's while the content of the paragraph decides it), as it is laid
/// out: `margin` holds its margins resolved against `inline_basis`.
fn across_lines_of_child(
    tree: &LayoutSession<'_>,
    node: usize,
    margin: Edges<f32>,
    physical_width: Option<f32>,
    width_cap: Option<f32>,
    inline_basis: f32,
) -> AcrossLines {
    if crate::layout::dispatch::used_writing_mode(tree, node).is_vertical() {
        return AcrossLines::MaxContent;
    }
    // Without the width of the paragraph or of a page there is nothing for it
    // to fit.
    physical_width
        .or_else(|| open_width_room(tree, width_cap))
        .map_or(AcrossLines::MaxContent, |width_basis| {
            known_atomic_width(tree, node, width_basis, inline_basis).map_or_else(
                || {
                    // A box that shrinks to fit stays within its `min-width` and
                    // `max-width`, which are of the same basis.
                    let room = (width_basis - margin.left - margin.right).max(0.0);
                    AcrossLines::Room(clamp_block_width_with_edge_basis(
                        tree,
                        node,
                        Some(width_basis),
                        inline_basis,
                        room,
                    ))
                },
                AcrossLines::Width,
            )
        })
}

/// How tall a float or an atomic inline `node` of a horizontal paragraph is
/// measured across its lines, when its width, the extent it takes along them,
/// is what is wanted. A horizontal box keeps its max-content height. A
/// vertical one fits the room [`orthogonal_room`] gives it, as it is laid out.
fn across_lines_of_orthogonal(
    tree: &LayoutSession<'_>,
    node: usize,
    margin: Edges<f32>,
    definite_height: Option<f32>,
    height_cap: Option<f32>,
) -> AcrossLines {
    orthogonal_room(tree, node, margin, definite_height, height_cap)
        .map_or(AcrossLines::MaxContent, AcrossLines::Room)
}

/// The border-box width of the atomic inline `node` in a vertical paragraph
/// when its `width` is a length, a percentage of `physical_width`, the
/// physical width of the paragraph, or a keyword, within its `min-width` and
/// `max-width`. The percentages of its edges are of `inline_basis`, the
/// paragraph's inline extent. `None` for an `auto` width, which the box takes
/// by shrinking to fit the room it is offered.
fn known_atomic_width(
    tree: &LayoutSession<'_>,
    node: usize,
    physical_width: f32,
    inline_basis: f32,
) -> Option<f32> {
    let narrowest = horizontal_padding_border(tree, node, inline_basis);
    used_block_width_with_edge_basis(tree, node, Some(physical_width), inline_basis).map(|width| {
        clamp_block_width_with_edge_basis(tree, node, Some(physical_width), inline_basis, width)
            .max(narrowest)
    })
}

/// The percentage widths of a box that stand aside for the layout of a vertical
/// paragraph's float or atomic inline.
#[derive(Default)]
struct WidthOverrides {
    /// The replacements, in physical sizing.
    entries: Vec<OwnedPropertyOverride>,
    /// What the replacements make of the box among the ways it is laid out
    /// with them, or its own style: set when some width of the box is a
    /// percentage, also while none is replaced.
    variant: Option<u64>,
}

/// The `width`, `min-width` and `max-width` of `node` that are percentages,
/// which resolve to nothing without a basis, as overrides: `auto` and no limit
/// without a `basis`, and with one the `min-width` and `max-width` as the
/// lengths they come to. The `width` is left to the width the box is given.
fn percentage_width_overrides(
    tree: &LayoutSession<'_>,
    node: usize,
    basis: Option<f32>,
) -> WidthOverrides {
    use raikiri_style::ComputedLengthPercentageOrAuto as Length;
    let style = tree.physical_style(node);
    let in_percentages = |dimension: values::Dimension| {
        dimension.maybe_resolve(None::<f32>).is_none()
            && dimension.maybe_resolve(Some(0.0)).is_some()
    };
    let percentages: Vec<_> = [
        (LengthProperty::Width, style.size().width),
        (LengthProperty::MinWidth, style.min_size().width.into()),
        (LengthProperty::MaxWidth, style.max_size().width.into()),
    ]
    .into_iter()
    .filter(|&(_, dimension)| in_percentages(dimension))
    .collect();
    // The entries follow from which of the widths are percentages and from the
    // basis, which is all that tells one variant from another.
    let which = percentages
        .iter()
        .fold(0_u64, |which, &(property, _)| match property {
            LengthProperty::Width => which | 1,
            LengthProperty::MinWidth => which | 2,
            _ => which | 4,
        });
    let variant = (which != 0).then(|| {
        1 << 40
            | which << 33
            | u64::from(basis.is_some()) << 32
            | u64::from(basis.map_or(0, f32::to_bits))
    });
    let entries = percentages
        .into_iter()
        .filter_map(|(property, dimension)| {
            let entry = match basis {
                None => OwnedPropertyOverride::length(property, Length::Auto, false),
                Some(_) if property == LengthProperty::Width => return None,
                Some(basis) => {
                    let length = dimension.maybe_resolve(Some(basis))?.max(0.0);
                    OwnedPropertyOverride::length(property, Length::Px(length), true)
                }
            };
            Some(entry.expect("physical width"))
        })
        .collect();
    WidthOverrides { entries, variant }
}

/// What laying out a block child gives the line loop.
struct BlockChild {
    /// Out-of-flow candidates from this child's subtree, translated into the root's coordinates.
    oof_candidates: OofCandidates,
    /// Top of the block's border box, from the content-box top.
    top: f32,
    /// Where the content after the block starts, before `pending`: the
    /// bottom of its border box, or `y` itself when it is collapsed through.
    next_y: f32,
    /// Margins below the block that collapse with what follows: its own
    /// bottom margin with the ones that leave it through its last child, or
    /// everything up to here when the block is collapsed through.
    pending: CollapsibleMarginSet,
    /// Bottom of the floats placed inside the block, from its top;
    /// `NEG_INFINITY` when it has none.
    floats_bottom: f32,
    /// The block's top margin collapsed with the margins that leave it
    /// through its first child, which placed its box: `top` is `y` plus
    /// these collapsed with `pending`. For a collapsed-through box this is
    /// the full pending set, including its bottom margins. `None` when
    /// clearance or floats placed it instead.
    top_margin: Option<CollapsibleMarginSet>,
    /// No content or formatting boundary separates the margins through it.
    collapses_through: bool,
    /// The first baseline of the block, from the content-box top of the root,
    /// when it has one and the root lays out horizontal lines.
    first_baseline: Option<f32>,
    /// Its last baseline, measured like `first_baseline`.
    last_baseline: Option<f32>,
    marker_leading: f32,
    /// The height of the outside marker that the block's first line
    /// carries, when the block has that line.
    marker: Option<f32>,
}

impl BlockChild {
    /// A block that is not laid out with the lines: it takes no room in them.
    fn apart(y: f32, pending: CollapsibleMarginSet) -> Self {
        Self {
            oof_candidates: OofCandidates::new(),
            top: y,
            // The margins above it end the content before it, so none of
            // them collapses with what comes after it.
            next_y: y + pending.resolve(),
            pending: CollapsibleMarginSet::ZERO,
            floats_bottom: f32::NEG_INFINITY,
            top_margin: None,
            collapses_through: true,
            first_baseline: None,
            last_baseline: None,
            marker_leading: 0.0,
            marker: None,
        }
    }
}

/// The rendered legend of a fieldset root, laid out over the block-start
/// border of the root as block flow lays it out for a fieldset with block
/// content: the lines start below it, past the padding of the root.
fn legend_block_child(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: FlowGeometry,
    perform: bool,
) -> BlockChild {
    let parent = tree.document.parent_of(node).unwrap_or(node);
    let border = crate::layout::used_style_length_percentage(
        tree.physical_style(parent).border().top,
        geometry.width,
    )
    .unwrap_or(0.0);
    let placed = block_flow::legend::place_in_paragraph(
        tree,
        NodeId::from(node),
        if perform {
            RunMode::PerformLayout
        } else {
            RunMode::ComputeSize
        },
        parent_size_of(&geometry),
        [geometry.edges.0, geometry.edges.1],
        border,
    );
    BlockChild {
        oof_candidates: placed.oof_candidates,
        top: placed.top - geometry.top_edge,
        next_y: placed.content_offset,
        pending: CollapsibleMarginSet::ZERO,
        floats_bottom: f32::NEG_INFINITY,
        top_margin: None,
        collapses_through: false,
        first_baseline: None,
        last_baseline: None,
        marker_leading: 0.0,
        marker: None,
    }
}

fn translated_child_oof_candidates(output: &LayoutOutput, location: Point<f32>) -> OofCandidates {
    let mut candidates = output.oof_candidates.clone();
    candidates.translate(location);
    candidates
}

/// How low the floats reach before the float that starts a page, when `node`
/// is the box after that float, in the coordinates of `ctx`.
fn page_start_float_floor(
    tree: &LayoutSession<'_>,
    ctx: &BlockContext<'_>,
    node: usize,
) -> Option<f32> {
    tree.forced_break_float_floor.binary_search(&node).ok()?;
    ctx.page_start_float_floor()
}

/// Lay a block child out below the offset `y`, as wide as the content box
/// less its side margins, the way the parent's block algorithm lays out an
/// in-flow block (CSS 2.1 8.3.1): its top margin, with the margins of its
/// first child that leave it, collapses with the `pending` margins of the
/// block children above it. With `perform`, its final layout is stored.
#[allow(clippy::too_many_arguments)]
fn layout_block_child(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    node: usize,
    y: f32,
    pending: CollapsibleMarginSet,
    geometry: FlowGeometry,
    perform: bool,
    collapse_top: bool,
    marker_height: Option<f32>,
) -> BlockChild {
    if geometry.axes.writing_mode() != WritingMode::HorizontalTb {
        return layout_vertical_block_child(
            tree,
            ctx,
            node,
            y,
            pending,
            geometry,
            perform,
            collapse_top,
        );
    }
    if !in_the_roots_formatting_context(tree, node) {
        return layout_formatting_context_child(
            tree,
            ctx,
            node,
            y,
            pending,
            geometry,
            perform,
            collapse_top,
            marker_height,
        );
    }
    let mut margin = resolved_margins(tree, node, geometry.width);
    let stretch = (geometry.width - margin.left - margin.right).max(0.0);
    // The child shares this root's context, which is prepared for the width
    // its keyword `min-width` and `max-width` leave it.
    let width = crate::layout::dispatch::content_limits::with_width_limits(
        tree,
        node,
        parent_size_of(&geometry),
        stretch,
        |tree| {
            let width =
                own_inline_width(tree, node, &geometry).map_or(stretch, |own| own.at(stretch));
            clamp_block_width(tree, node, geometry.width, width)
        },
    );
    // `auto` side margins share the room the block leaves (CSS 2.1 10.3.3),
    // as in taffy's block algorithm: both auto centre the block, one auto
    // takes all of it.
    let style_margin = tree.physical_style(node).margin();
    let room = geometry.width - width - margin.left - margin.right;
    let free = room.max(0.0);
    let (left_auto, right_auto) = (style_margin.left.is_auto(), style_margin.right.is_auto());
    if let Some(offset) = block_flow::justified_offset(
        tree,
        node,
        geometry.axes.direction() == Direction::Rtl,
        room,
    ) {
        // `justify-self` places a block whose margins are not auto.
        margin.left += offset;
    } else if geometry.axes.direction() == Direction::Rtl
        && (room < 0.0 || (!left_auto && !right_auto))
    {
        // CSS 2.2 10.3.3 solves an over-constrained RTL block by changing
        // its used left margin, and a block that overflows counts auto margins
        // as zero. Apply it before creating the child BFC.
        margin.left = geometry.width - width - margin.right;
    } else {
        match (left_auto, right_auto) {
            (true, true) => margin.left = free / 2.0,
            (true, false) => margin.left = free,
            _ => {}
        }
    }
    // The first pass discovers margins that escape the child. Retry against
    // its final normal-flow origin before committing shared float geometry.
    // Clearance (CSS 2.1 9.5.2): a cleared block whose top border edge would
    // sit above the floats it clears is placed below them, and its top
    // margin no longer collapses with the margins above it.
    let clear = tree.physical_style(node).clear();
    if tree.forced_break_clearance.binary_search(&node).is_err() {
        ctx.clear_line_extensions(clear);
    }
    // The box after the float that starts a page is held below the floats
    // before that float as well.
    let floor = page_start_float_floor(tree, ctx, node);
    let clear_y = ctx
        .cleared_threshold(clear)
        .into_iter()
        .chain(floor)
        .map(|threshold| threshold - geometry.top_edge)
        .fold(f32::NEG_INFINITY, f32::max);
    let origin_resolved = ctx.origin_resolved();
    let mut guess = if origin_resolved && collapse_top {
        y.max(clear_y)
    } else {
        (y + pending.collapse_with_margin(margin.top).resolve()).max(clear_y)
    };
    // The context measures from the root's border box; the insets are added
    // to the root's own. The right inset follows the used width, as in
    // taffy's own in-flow loop.
    let right = geometry.width - margin.left - width + geometry.edges.1;
    let snapshot = origin_resolved.then(|| ctx.snapshot());
    let keeps_lines = keeps_lines(tree, node, &geometry);
    let (output, floats_bottom, top, after, has_clearance, top_set) = loop {
        let mut child_ctx = ctx.sub_context_for_collapsing_child(
            geometry.top_edge + guess,
            [geometry.edges.0 + margin.left, right],
            geometry.top_edge + y,
            pending.collapse_with_margin(margin.top),
            collapse_top,
        );
        child_ctx.set_origin_resolved(origin_resolved);
        let inputs = LayoutInput {
            run_mode: if perform || keeps_lines {
                RunMode::PerformLayout
            } else {
                RunMode::ComputeSize
            },
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size {
                width: Some(width),
                height: None,
            },
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            parent_size: Size {
                width: Some(geometry.width),
                height: geometry.definite_height,
            },
            available_space: Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::MaxContent,
            },
            // The block is in the paragraph's formatting context: the margins of
            // its first and last children collapse through it unless its padding,
            // border or height keep them in (taffy decides and returns them).
            vertical_margins_are_collapsible: Line::TRUE,
        };
        let mut measure = |tree: &mut LayoutSession<'_>| {
            tree.compute_child_layout_with_block_ctx(
                NodeId::from(node),
                inputs,
                Some(&mut child_ctx),
            )
        };
        let output = if marker_height.is_some() {
            tree.with_baseline_measure(node, measure)
        } else {
            measure(tree)
        };
        let floats_bottom = child_ctx.floated_content_height_contribution();
        let adjoining = child_ctx.top_adjoining_floats();
        ctx.merge_adjoining_floats(adjoining);
        let top_set = output.top_margin.collapse_with_margin(margin.top);
        let bottom_set = output.bottom_margin.collapse_with_margin(margin.bottom);
        let hypothetical = if origin_resolved && collapse_top {
            ctx.hypothetical_top_position(pending.collapse_with_set(top_set))
                .unwrap_or(y)
        } else {
            y + pending.collapse_with_set(top_set).resolve()
        };
        let has_clearance = (clear != Clear::None || floor.is_some())
            && ((collapse_top && ctx.has_adjoining_float(clear)) || hypothetical < clear_y);
        let (top, after) = if has_clearance {
            {
                let top = clear_y
                    - if collapse_top && !origin_resolved {
                        pending.resolve()
                    } else {
                        0.0
                    };
                (top, (top + output.size.height, bottom_set))
            }
        } else if output.margins_can_collapse_through {
            // An empty block: its margins and the ones above it are one set, and
            // its box sits where that set would put the next box's top.
            let through = pending
                .collapse_with_set(top_set)
                .collapse_with_set(bottom_set);
            (
                if collapse_top {
                    y
                } else {
                    y + pending.collapse_with_set(top_set).resolve()
                },
                (y, through),
            )
        } else {
            let top = if collapse_top {
                y
            } else {
                y + pending.collapse_with_set(top_set).resolve()
            };
            (top, (top + output.size.height, bottom_set))
        };
        if let Some(snapshot) = &snapshot
            && ctx.has_floats()
            && (top - guess).abs() > 0.001
        {
            ctx.restore(snapshot);
            guess = top;
            continue;
        }
        break (output, floats_bottom, top, after, has_clearance, top_set);
    };
    // Apply marker leading after the normal float-origin reconciliation.
    // Exclusions remain at their normal positions, as for the child before
    // its marker translates the border box and its painted descendants.
    let gap = output.baselines.first.map_or(0.0, |baseline| {
        super::outside_marker::leading(marker_height, baseline)
    });
    let top = top + gap;
    let after = (after.0 + gap, after.1);
    ctx.add_child_floated_content_height_contribution(geometry.top_edge + guess + floats_bottom);
    let mut child_candidates = OofCandidates::new();
    if perform {
        // A relatively positioned block is moved from its place by its
        // offsets, which taffy carries in the layout location.
        let (dx, dy) = relative_inset(
            tree,
            node,
            relative_width(&geometry),
            relative_height(&geometry),
            geometry.axes,
        );
        let location = Point {
            x: geometry.edges.0 + margin.left + dx,
            y: geometry.top_edge + top + dy,
        };
        child_candidates = translated_child_oof_candidates(&output, location);
        commit_child_layout(tree, node, &output, location, geometry.width);
    }
    BlockChild {
        oof_candidates: child_candidates,
        top,
        next_y: after.0,
        pending: after.1,
        floats_bottom: floats_bottom + (guess - top),
        top_margin: (!has_clearance).then(|| {
            if output.margins_can_collapse_through {
                after.1
            } else {
                pending.collapse_with_set(top_set)
            }
        }),
        collapses_through: !has_clearance && output.margins_can_collapse_through,
        first_baseline: output.baselines.first.map(|baseline| top + baseline),
        last_baseline: output
            .baselines
            .last_or_first()
            .map(|baseline| top + baseline),
        marker_leading: gap,
        marker: marker_height.filter(|_| output.baselines.first.is_some()),
    }
}

/// Where [`place_block_across`] left the content that follows the block.
pub(crate) struct PlacedBlock {
    /// Where the content after the block starts, before `pending`.
    pub(crate) next_y: f32,
    /// Margins below the block that collapse with what follows.
    pub(crate) pending: CollapsibleMarginSet,
    /// The first baseline of the block, from the content-box top of the root.
    pub(crate) first_baseline: Option<f32>,
    /// Its last baseline, measured like `first_baseline`.
    pub(crate) last_baseline: Option<f32>,
}

/// Lay out the block box `node` of the root on its own, as a box of a
/// formatting context of its own that spans `geometry.width`, with the content
/// above it ending at `y` and the margins of `pending` below that.
///
/// A column spanner is placed this way: the lines around it were broken at the
/// width of a column, and it spans all of them. It establishes a formatting
/// context, which keeps the margins and the floats of its children inside it
/// (CSS Multi-column Layout 1, 6.1).
pub(crate) fn place_block_across(
    tree: &mut LayoutSession<'_>,
    node: usize,
    y: f32,
    pending: CollapsibleMarginSet,
    geometry: FlowGeometry,
    perform: bool,
) -> PlacedBlock {
    let mut bfc = BlockFormattingContext::new();
    let mut ctx = bfc.root_block_context();
    let inline_insets = geometry.inline_axis_insets();
    ctx.set_width(geometry.width + inline_insets.0 + inline_insets.1);
    let block = layout_formatting_context_child(
        tree, &mut ctx, node, y, pending, geometry, perform, false, None,
    );
    PlacedBlock {
        next_y: block.next_y,
        pending: block.pending,
        first_baseline: block.first_baseline,
        last_baseline: block.last_baseline,
    }
}

/// Lay out an ordinary block child along a vertical root's block axis.
///
/// Taffy resolves the percentage padding of a block container against the
/// width of its parent, but the containing block of a child that lays out on
/// horizontal axes is the vertical root, whose inline size is its physical
/// height (CSS Writing Modes 4 §7.1). The child is laid out, and measured for
/// its width, with its padding resolved against that inline size, as a child
/// of a vertical block container is.
#[allow(clippy::too_many_arguments)]
fn layout_vertical_block_child(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    node: usize,
    y: f32,
    pending: CollapsibleMarginSet,
    geometry: FlowGeometry,
    perform: bool,
    collapse_top: bool,
) -> BlockChild {
    if pads_by_percentage_on_physical_axes(tree, node) {
        let inline_basis = geometry.axes.inline_extent(geometry.content_size);
        return tree.with_local_resolved_edges(node, inline_basis, |tree| {
            layout_vertical_block_child_with_edges(
                tree,
                ctx,
                node,
                y,
                pending,
                geometry,
                perform,
                collapse_top,
            )
        });
    }
    layout_vertical_block_child_with_edges(
        tree,
        ctx,
        node,
        y,
        pending,
        geometry,
        perform,
        collapse_top,
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_vertical_block_child_with_edges(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    node: usize,
    y: f32,
    pending: CollapsibleMarginSet,
    geometry: FlowGeometry,
    perform: bool,
    collapse_top: bool,
) -> BlockChild {
    let inline_basis = geometry.axes.inline_extent(geometry.content_size);
    // The width of a block child is its block size when it is vertical too, a
    // percentage of the root's block size, which reads as `auto` while the
    // root's content decides it (CSS Sizing 3 §5.2.1). A horizontal child is
    // an orthogonal flow, whose percentage inline size refers to the initial
    // containing block, the page area within the root's `max-width`, then
    // (CSS Writing Modes 4 §7.3).
    let child_vertical = crate::layout::dispatch::used_writing_mode(tree, node).is_vertical();
    let basis = geometry
        .vertical_width
        .or_else(|| open_width_room(tree, geometry.width_cap).filter(|_| !child_vertical));
    let mut margin = resolved_margins(tree, node, inline_basis);
    let style_margin = tree.physical_style(node).margin();
    let vertical_rl = matches!(
        geometry.axes.writing_mode(),
        WritingMode::VerticalRl | WritingMode::SidewaysRl
    );
    let (block_start_margin, block_end_margin) = if vertical_rl {
        (margin.right, margin.left)
    } else {
        (margin.left, margin.right)
    };
    // A border box is never narrower than its padding and border, whatever
    // width it states: a flex container takes the width it is given as it is.
    let narrowest = horizontal_padding_border(tree, node, inline_basis);
    // A `stretch` width fills the same `basis`, less the margins the root holds
    // in (CSS Sizing 4 §5.1): a vertical child of a root whose content decides
    // its width acts as `auto`, and a horizontal one fills the page area.
    let stretched_width = basis
        .filter(|_| {
            matches!(
                tree.physical_style(node).size().width.expand(),
                ExpandedDimension::Stretch
            )
        })
        .map(|room| {
            let (held_left, held_right) = if vertical_rl {
                (geometry.held_margins.end, geometry.held_margins.start)
            } else {
                (geometry.held_margins.start, geometry.held_margins.end)
            };
            let taken = if held_left { margin.left } else { 0.0 }
                + if held_right { margin.right } else { 0.0 };
            (room - taken).max(0.0)
        });
    let width = used_block_width_with_edge_basis(tree, node, basis, inline_basis)
        .or(stretched_width)
        .map(|width| {
            clamp_block_width_with_edge_basis(tree, node, basis, inline_basis, width).max(narrowest)
        });
    let parent_size = Size {
        width: basis,
        height: Some(inline_basis),
    };
    let shares_context = shares_vertical_root_context(tree, node, geometry.axes.writing_mode());
    // A horizontal child with an auto or `fit-content` width is an orthogonal
    // flow, which takes the fit-content width in the room the root leaves it
    // (CSS Writing Modes 4 §7.3.1): the root's content width less the child's
    // margins. A root whose width depends on its content leaves no definite
    // room. A `min-content` width takes the min-content width.
    let width = width.or_else(|| {
        let room = geometry
            .vertical_width
            .map(|width| (width - margin.left - margin.right).max(0.0));
        orthogonal_fit_content_width(tree, node, room, parent_size)
    });
    let stated_height = used_block_height(tree, node, inline_basis);
    // A content measure returns the entire table wrapper, including its
    // caption. An authored height still sizes only the table's grid box.
    let measured_table_height = stated_height.is_none()
        && matches!(
            tree.nodes[node].display(),
            DisplayValue::Table | DisplayValue::InlineTable
        )
        && !child_vertical;
    // A `stretch` height fills the inline extent of the root, less the margins,
    // when that is definite; a horizontal child would otherwise be as high as
    // its content.
    let stretches_inline_size = geometry.definite_height.is_some()
        && matches!(
            tree.physical_style(node).size().height.expand(),
            ExpandedDimension::Stretch
        );
    // The keyword `min-height` and `max-height` of a vertical child stand for
    // sizes of its content, which the root resolves in the room it leaves the
    // child before the child is laid out at the size they give.
    let keyword_limits = |tree: &mut LayoutSession<'_>, room: f32| {
        crate::layout::dispatch::content_limits::vertical_child_inline_bounds(
            tree,
            node,
            parent_size,
            room,
        )
    };
    let own_inline_size = stated_height
        .map(OwnWidth::Fixed)
        .or_else(|| content_keyword_width(tree, node, false, parent_size))
        .or_else(|| {
            if stretches_inline_size {
                None
            } else {
                orthogonal_content_height(tree, node, width, parent_size, shares_context)
            }
        });
    let clear = tree.physical_style(node).clear();
    if tree.forced_break_clearance.binary_search(&node).is_err() {
        ctx.clear_line_extensions(clear);
    }
    let clear_y = ctx
        .cleared_threshold(clear)
        .map_or(f32::NEG_INFINITY, |threshold| threshold - geometry.top_edge);
    let clears_adjoining_float =
        clear != Clear::None && collapse_top && ctx.has_top_adjoining_float(clear);
    let origin_resolved = ctx.origin_resolved();
    let top_margin = pending.collapse_with_margin(block_start_margin);
    let hypothetical = if collapse_top {
        ctx.hypothetical_top_position(top_margin)
            .unwrap_or(geometry.top_edge + y + top_margin.resolve())
    } else {
        geometry.top_edge + y + top_margin.resolve()
    };
    let adjoining_float = collapse_top && ctx.has_top_adjoining_float(Clear::Both);
    let forced_clearance = clears_adjoining_float;
    let min_y = if forced_clearance {
        ctx.cleared_threshold(clear).unwrap_or(hypothetical)
    } else if adjoining_float {
        geometry.top_edge + y
    } else {
        hypothetical
    };
    // An independent vertical context still avoids the parent's floats, while
    // its descendants lay out without receiving that context.
    let mut slot = None;
    let mut slot_separated = false;
    let mut inline_stretch = (inline_basis - margin.top - margin.bottom).max(0.0);
    let height = if !shares_context && (forced_clearance || ctx.has_active_floats(min_y)) {
        let node_id = NodeId::from(node);
        // The float context runs from line-left, the bottom of `sideways-lr`.
        let line_left_margins = if geometry.axes.writing_mode() == WritingMode::SidewaysLr {
            [margin.bottom, margin.top]
        } else {
            [margin.top, margin.bottom]
        };
        let placed = ctx.find_box_slot(
            min_y,
            line_left_margins,
            if geometry.axes.direction() == Direction::Ltr {
                values::Direction::Ltr
            } else {
                values::Direction::Rtl
            },
            clear,
            |probe| match probe {
                BoxProbe::Width { stretch } => {
                    let stretch = stretch.max(-(margin.top + margin.bottom));
                    let keywords = keyword_limits(tree, stretch.max(0.0));
                    clamp_block_height_within(
                        tree,
                        node,
                        inline_basis,
                        own_inline_size.map_or(stretch, |own| own.at(stretch)),
                        keywords,
                    )
                }
                BoxProbe::Height {
                    width: inline_size, ..
                } => {
                    let inputs = LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        sizing_mode: SizingMode::InherentSize,
                        axis: RequestedAxis::Both,
                        known_dimensions: Size {
                            width,
                            height: Some(inline_size),
                        },
                        known_dimensions_are_definite: Size {
                            width: width.is_some(),
                            height: true,
                        },
                        parent_size,
                        available_space: Size {
                            width: width
                                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
                            height: AvailableSpace::Definite(inline_size),
                        },
                        vertical_margins_are_collapsible: Line::FALSE,
                    };
                    let compute = |tree: &mut LayoutSession<'_>| {
                        let keywords = keyword_limits(tree, inline_size);
                        with_parent_inline_limits(tree, node, keywords, |tree| {
                            tree.compute_child_layout_with_block_ctx(node_id, inputs, None)
                        })
                    };
                    let output = if measured_table_height {
                        tree.with_measured_table_height(node, compute)
                    } else {
                        compute(tree)
                    };
                    output.size.width
                }
            },
        );
        let separation_origin = if adjoining_float {
            geometry.top_edge + y
        } else {
            hypothetical
        };
        slot_separated = forced_clearance || placed.slot.y > separation_origin + 0.001;
        inline_stretch = placed.slot.stretch_width;
        slot = Some(placed.slot);
        placed.width
    } else {
        own_inline_size.map_or(inline_stretch, |own| own.at(inline_stretch))
    };
    let keywords = keyword_limits(tree, inline_stretch);
    let height = clamp_block_height_within(tree, node, inline_basis, height, keywords)
        .max(vertical_padding_border(tree, node, inline_basis));
    let inline_free = inline_stretch - height;
    let auto_margins =
        u8::from(style_margin.top.is_auto()) + u8::from(style_margin.bottom.is_auto());
    let auto_top = if style_margin.top.is_auto() {
        inline_free.max(0.0) / f32::from(auto_margins.max(1))
    } else {
        0.0
    };
    let auto_bottom = if style_margin.bottom.is_auto() {
        inline_free.max(0.0) / f32::from(auto_margins.max(1))
    } else {
        0.0
    };
    if slot.is_none() {
        if style_margin.top.is_auto() {
            margin.top = auto_top;
        }
        if style_margin.bottom.is_auto() {
            margin.bottom = auto_bottom;
        }
    }
    let inline_insets = geometry.inline_axis_insets();
    // `justify-self` places a child whose margins are not auto along the
    // inline axis, measured here from its start, or from the start of the
    // room a float leaves.
    let justified =
        block_flow::justified_offset_along(tree, node, true, false, inline_free).unwrap_or(0.0);
    // The inline start is the bottom in `rtl`, or in `ltr` in `sideways-lr`,
    // whose line-left edge, which floats are placed from, is the bottom.
    let sideways_lr = geometry.axes.writing_mode() == WritingMode::SidewaysLr;
    let start_is_bottom = (geometry.axes.direction() == Direction::Rtl) != sideways_lr;
    let (start_margin, start_auto) = if start_is_bottom {
        (margin.bottom, auto_bottom)
    } else {
        (margin.top, auto_top)
    };
    let inline_start = slot.map_or(justified + start_margin, |slot| {
        let slot_start = slot.x - inline_insets.0;
        justified
            + match geometry.axes.direction() {
                Direction::Ltr => slot_start + start_auto,
                // RTL inline-start is the slot's far edge; its auto margin moves inward.
                Direction::Rtl => inline_basis - slot_start - slot.border_width + start_auto,
            }
    });
    // Where the box is from the line-left edge the float context runs from:
    // its inline start in `ltr`, the far side of its line-right edge in `rtl`.
    let line_left = match geometry.axes.direction() {
        Direction::Ltr => inline_start,
        Direction::Rtl => inline_basis - inline_start - height,
    };
    let mut guess = if origin_resolved && collapse_top {
        y.max(clear_y)
    } else {
        (y + pending.collapse_with_margin(block_start_margin).resolve()).max(clear_y)
    };
    let snapshot = (shares_context && origin_resolved).then(|| ctx.snapshot());
    let (
        output,
        floats_bottom,
        block_start,
        after,
        has_clearance,
        top_set,
        margins_can_collapse_through,
    ) = loop {
        let (output, floats_bottom, adjoining) = {
            let mut child_ctx = shares_context.then(|| {
                let mut child_ctx = ctx.sub_context_for_collapsing_child(
                    geometry.top_edge + guess,
                    [
                        inline_insets.0 + line_left,
                        inline_basis - line_left - height + inline_insets.1,
                    ],
                    geometry.top_edge + y,
                    pending.collapse_with_margin(block_start_margin),
                    collapse_top,
                );
                child_ctx.set_origin_resolved(origin_resolved);
                child_ctx
            });
            let inputs = LayoutInput {
                run_mode: if perform {
                    RunMode::PerformLayout
                } else {
                    RunMode::ComputeSize
                },
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size {
                    width,
                    height: Some(height),
                },
                known_dimensions_are_definite: Size {
                    width: width.is_some(),
                    height: true,
                },
                parent_size,
                available_space: Size {
                    width: width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
                    height: AvailableSpace::Definite(height),
                },
                vertical_margins_are_collapsible: if shares_context {
                    Line::TRUE
                } else {
                    Line::FALSE
                },
            };
            let node_id = NodeId::from(node);
            let mut compute = |tree: &mut LayoutSession<'_>| {
                with_parent_inline_limits(tree, node, keywords, |tree| {
                    if shares_context {
                        tree.context.keep_text_group =
                            !matches!(tree.context.text_group, TextGroupScope::None);
                        tree.compute_child_layout_with_block_ctx(
                            node_id,
                            inputs,
                            child_ctx.as_mut(),
                        )
                    } else {
                        tree.compute_child_layout(node_id, inputs)
                    }
                })
            };
            let output = if measured_table_height {
                tree.with_measured_table_height(node, compute)
            } else {
                compute(tree)
            };
            let floats_bottom = child_ctx.as_ref().map_or(
                f32::NEG_INFINITY,
                BlockContext::floated_content_height_contribution,
            );
            let adjoining = child_ctx
                .as_ref()
                .map_or([false; 2], BlockContext::top_adjoining_floats);
            (output, floats_bottom, adjoining)
        };
        // Taffy's collapse-through flag follows physical height; a vertical
        // block's extent is its physical width, which must also be empty.
        let margins_can_collapse_through =
            output.margins_can_collapse_through && output.size.width == 0.0;
        ctx.merge_adjoining_floats(adjoining);
        let top_set = output.top_margin.collapse_with_margin(block_start_margin);
        let bottom_set = output.bottom_margin.collapse_with_margin(block_end_margin);
        let hypothetical = if origin_resolved && collapse_top {
            ctx.hypothetical_top_position(pending.collapse_with_set(top_set))
                .unwrap_or(y)
        } else {
            y + pending.collapse_with_set(top_set).resolve()
        };
        let has_clearance = slot_separated
            || clear != Clear::None && (clears_adjoining_float || hypothetical < clear_y);
        let (block_start, after) = if let Some(slot) = slot {
            let block_start = if collapse_top && !slot_separated {
                y
            } else {
                slot.y - geometry.top_edge
            };
            (block_start, (block_start + output.size.width, bottom_set))
        } else if has_clearance {
            let block_start = clear_y
                - if collapse_top && !origin_resolved {
                    pending.resolve()
                } else {
                    0.0
                };
            (block_start, (block_start + output.size.width, bottom_set))
        } else if margins_can_collapse_through {
            let through = pending
                .collapse_with_set(top_set)
                .collapse_with_set(bottom_set);
            (
                if collapse_top {
                    y
                } else {
                    y + pending.collapse_with_set(top_set).resolve()
                },
                (y, through),
            )
        } else {
            let block_start = if collapse_top {
                y
            } else {
                y + pending.collapse_with_set(top_set).resolve()
            };
            (block_start, (block_start + output.size.width, bottom_set))
        };
        if let Some(snapshot) = &snapshot
            && ctx.has_floats()
            && (block_start - guess).abs() > 0.001
        {
            ctx.restore(snapshot);
            guess = block_start;
            continue;
        }
        break (
            output,
            floats_bottom,
            block_start,
            after,
            has_clearance,
            top_set,
            margins_can_collapse_through,
        );
    };
    ctx.add_child_floated_content_height_contribution(geometry.top_edge + guess + floats_bottom);
    let physical = geometry.axes.rect(
        geometry.content_size,
        shodo::geometry::LogicalRect {
            inline_start,
            block_start,
            inline_size: output.size.height,
            block_size: output.size.width,
        },
    );
    let mut child_candidates = OofCandidates::new();
    if perform {
        let (dx, dy) = relative_inset(
            tree,
            node,
            relative_width(&geometry),
            relative_height(&geometry),
            geometry.axes,
        );
        let location = Point {
            x: geometry.insets.left + physical.x + dx,
            y: geometry.insets.top + physical.y + dy,
        };
        child_candidates = translated_child_oof_candidates(&output, location);
        commit_child_layout(tree, node, &output, location, inline_basis);
        // The baseline the block exported, where normal flow placed it: the
        // root's own baseline may come from it. A block whose block axis runs
        // the other way measures its baseline from the opposite edge.
        tree.nodes[node].vertical_first_baseline = output
            .baselines
            .first
            .filter(|_| {
                crate::layout::dispatch::block_right_to_left(tree, node) == Some(vertical_rl)
            })
            .map(|baseline| block_start + baseline);
    }
    let collapses_through = !has_clearance && margins_can_collapse_through;
    BlockChild {
        oof_candidates: child_candidates,
        top: block_start,
        next_y: after.0,
        pending: after.1,
        floats_bottom: floats_bottom + (guess - block_start),
        top_margin: (!has_clearance).then(|| {
            if margins_can_collapse_through {
                after.1
            } else {
                pending.collapse_with_set(top_set)
            }
        }),
        collapses_through,
        first_baseline: None,
        last_baseline: None,
        marker_leading: 0.0,
        marker: None,
    }
}

/// Whether a measure of the paragraph laid out with `geometry` lays out its
/// block child `node` in full. The columns of a paragraph break between the
/// lines of such a block, so a measure of their height needs the lines, which
/// only a layout of the block keeps. The layout that places the paragraph
/// lays the block out again.
fn keeps_lines(tree: &LayoutSession<'_>, node: usize, geometry: &FlowGeometry) -> bool {
    geometry.blocks_apart
        && crate::layout::multicol::paragraph_spanners::breaks_between_lines(tree, node)
}

/// Whether the block child `node` takes part in the root's block formatting
/// context, as the block algorithm decides for an in-flow item (see
/// `shares_context` in [`block_flow`]): a block box that is not a scroll container
/// and does not align its content. Flow roots, flex and grid containers and
/// scroll containers establish formatting contexts of their own, and a
/// replaced element or form control keeps its border box clear of the
/// root's floats (CSS 2.1 §9.5), as such a box does.
fn in_the_roots_formatting_context(tree: &LayoutSession<'_>, node: usize) -> bool {
    let style = tree.query_style(node, ReadRole::BlockContainer);
    let overflow = style.overflow();
    tree.nodes[node].layout_display() == Display::Block
        && !style.is_replaced()
        && !style.avoids_floats()
        && !crate::layout::dispatch::is_table_box(tree.nodes[node].display())
        && !overflow.x.is_scroll_container()
        && !overflow.y.is_scroll_container()
        && !style.contain().establishes_independent_formatting_context()
        && tree.physical_style(node).align_content().keyword == AlignContentKeyword::Normal
}

/// Whether the block child `node` of a vertical root laid out in
/// `root_writing_mode` takes part in the root's block formatting context: it
/// does when it has the root's writing mode and does not align its content. A
/// child with another writing mode, even one that flows in the same block
/// direction as `sideways-lr` does in a `vertical-lr` root (CSS Writing Modes
/// 4 §3.1), or that flows the other way, across or against the root, is laid
/// out as the root of a context of its own, whose margins do not collapse with
/// its content's and which does not overlap the root's floats.
fn shares_vertical_root_context(
    tree: &LayoutSession<'_>,
    node: usize,
    root_writing_mode: WritingMode,
) -> bool {
    in_the_roots_formatting_context(tree, node)
        && super::style::shodo_writing_mode(
            crate::layout::dispatch::used_writing_mode(tree, node),
            node,
        )
        .is_ok_and(|writing_mode| writing_mode == root_writing_mode)
        && tree.physical_style(node).align_content().keyword == AlignContentKeyword::Normal
        && crate::layout::dispatch::block_right_to_left(tree, node).is_some_and(|node_direction| {
            node_direction
                == matches!(
                    root_writing_mode,
                    WritingMode::VerticalRl | WritingMode::SidewaysRl
                )
        })
}

/// Whether the margins of the block children of the vertical root `root` at
/// its block-start and block-end edges stay inside it, for a `stretch` width of
/// a child to leave out of its room. A margin escapes through an edge when the
/// root takes part in the formatting context of its parent, which offers its
/// margins to `collapsible`, and no border or padding of `insets` lies at the
/// edge (CSS 2.1 8.3.1). A root that is a context of its own, or flows across
/// its parent, holds both.
pub(crate) fn held_block_margins(
    tree: &LayoutSession<'_>,
    root: usize,
    root_writing_mode: WritingMode,
    collapsible: Line<bool>,
    insets: Edges<f32>,
) -> Line<bool> {
    let shares = tree.taffy_parent_of(root).is_some_and(|parent| {
        super::style::shodo_writing_mode(
            crate::layout::dispatch::used_writing_mode(tree, parent),
            parent,
        )
        .is_ok_and(|parent_writing_mode| {
            parent_writing_mode == root_writing_mode
                && shares_vertical_root_context(tree, root, parent_writing_mode)
        })
    });
    let (start_inset, end_inset) = match root_writing_mode {
        WritingMode::VerticalRl | WritingMode::SidewaysRl => (insets.right, insets.left),
        _ => (insets.left, insets.right),
    };
    Line {
        start: !(shares && collapsible.start && start_inset == 0.0),
        end: !(shares && collapsible.end && end_inset == 0.0),
    }
}

/// Lay out a block child that establishes a formatting context of its own
/// the way taffy's block algorithm does (CSS 2.1 9.4.1, 9.5): its top margin
/// collapses with the margins above it but not with its children's, and its
/// border box does not overlap the floats beside it: it is placed beside
/// them where it fits, narrowed to the room they leave, or below them.
#[allow(clippy::too_many_arguments)]
fn layout_formatting_context_child(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    node: usize,
    y: f32,
    pending: CollapsibleMarginSet,
    geometry: FlowGeometry,
    perform: bool,
    collapse_top: bool,
    marker_height: Option<f32>,
) -> BlockChild {
    let margin = resolved_margins(tree, node, geometry.width);
    let style_margin = tree.physical_style(node).margin();
    let clear = tree.physical_style(node).clear();
    if tree.forced_break_clearance.binary_search(&node).is_err() {
        ctx.clear_line_extensions(clear);
    }
    let x_margins = margin.left + margin.right;
    let top_margin = pending.collapse_with_margin(margin.top);
    let hypothetical = if collapse_top {
        ctx.hypothetical_top_position(top_margin)
            .unwrap_or(geometry.top_edge + y + top_margin.resolve())
    } else {
        geometry.top_edge + y + top_margin.resolve()
    };
    let adjoining_float = collapse_top && ctx.has_adjoining_float(Clear::Both);
    // The box after the float that starts a page is held below the floats
    // before that float as well.
    let floor = page_start_float_floor(tree, ctx, node);
    let forced_clearance = collapse_top
        && (ctx.has_adjoining_float(clear)
            || floor.is_some_and(|floor| floor > hypothetical + 0.001));
    let min_y = if forced_clearance {
        ctx.cleared_threshold(clear)
            .into_iter()
            .chain(floor)
            .reduce(f32::max)
            .unwrap_or(hypothetical)
    } else if adjoining_float {
        // An adjoining float moves with the escaping margin strut.
        geometry.top_edge + y
    } else {
        hypothetical
    };
    let min_y = floor.map_or(min_y, |floor| min_y.max(floor));
    // `(stretch width, border-box position, whether floats narrowed it)`.

    let own = own_inline_width(tree, node, &geometry);
    let rtl = geometry.axes.direction() == Direction::Rtl;
    // The room beside the floats starts on the side the container's
    // direction leads with: that side absorbs the margin into a float there.
    let direction = if rtl {
        values::Direction::Rtl
    } else {
        values::Direction::Ltr
    };
    let (stretch, position, beside_floats) = if ctx.has_active_floats(min_y) {
        let placed = ctx.find_box_slot(
            min_y,
            [margin.left, margin.right],
            direction,
            clear,
            |probe| match probe {
                BoxProbe::Width { stretch } => {
                    let stretch = stretch.max(-x_margins);
                    clamp_block_width(
                        tree,
                        node,
                        geometry.width,
                        own.map_or(stretch, |own| own.at(stretch)),
                    )
                }
                BoxProbe::Height { width, .. } => {
                    let inputs =
                        formatting_context_inputs(&geometry, RunMode::ComputeSize, width, width);
                    tree.compute_child_layout(NodeId::from(node), inputs)
                        .size
                        .height
                }
            },
        );
        let (start, stretch) = placed.stretch_room(direction);
        (
            stretch.max(-x_margins),
            Point {
                x: start,
                y: placed.slot.y,
            },
            true,
        )
    } else {
        (
            geometry.width - x_margins,
            Point {
                x: geometry.edges.0,
                y: min_y,
            },
            false,
        )
    };
    let width = clamp_block_width(
        tree,
        node,
        geometry.width,
        own.map_or(stretch, |own| own.at(stretch)),
    );
    let inputs = formatting_context_inputs(
        &geometry,
        if perform || keeps_lines(tree, node, &geometry) {
            RunMode::PerformLayout
        } else {
            RunMode::ComputeSize
        },
        width,
        stretch,
    );
    let output = if marker_height.is_some() {
        tree.with_baseline_measure(node, |tree| {
            tree.compute_child_layout(NodeId::from(node), inputs)
        })
    } else {
        tree.compute_child_layout(NodeId::from(node), inputs)
    };
    let gap = output.baselines.first.map_or(0.0, |baseline| {
        super::outside_marker::leading(marker_height, baseline)
    });
    // `auto` side margins share the room the box leaves; beside floats the
    // slot already holds the non-`auto` margins.
    let free = (stretch - output.size.width).max(0.0);
    let autos = u8::from(style_margin.left.is_auto()) + u8::from(style_margin.right.is_auto());
    let auto_left = if style_margin.left.is_auto() {
        free / f32::from(autos.max(1))
    } else {
        0.0
    };
    let justified = block_flow::justified_offset(tree, node, rtl, stretch - output.size.width);
    let extra_left = if let Some(offset) = justified {
        // `justify-self` places a box whose margins are not auto, in the
        // room the floats leave it, where the slot already holds the margins.
        if beside_floats {
            offset
        } else {
            margin.left + offset
        }
    } else if beside_floats {
        // The slot already holds the margins: an over-constrained RTL box
        // keeps the end of the room, as below.
        if rtl && (autos == 0 || output.size.width > stretch) {
            stretch - output.size.width
        } else {
            auto_left
        }
    } else if (autos == 0 || output.size.width > stretch) && rtl {
        // CSS 2.2 10.3.3 solves an over-constrained RTL block by changing
        // its used left margin. A block that overflows counts auto margins as
        // zero, so it is over-constrained as well.
        geometry.width - output.size.width - margin.right
    } else {
        margin.left + auto_left
    };
    let separation_origin = if adjoining_float {
        geometry.top_edge + y
    } else {
        hypothetical
    };
    let separated = forced_clearance || position.y > separation_origin;
    let top = if collapse_top && !separated {
        y
    } else {
        position.y - geometry.top_edge
    };
    // Chromium translates the already selected slot without changing its
    // float exclusions, width, clearance or margin-collapse decisions.
    let top = top + gap;
    let mut child_candidates = OofCandidates::new();
    if perform {
        let (dx, dy) = relative_inset(
            tree,
            node,
            relative_width(&geometry),
            relative_height(&geometry),
            geometry.axes,
        );
        let location = Point {
            x: position.x + extra_left + dx,
            y: geometry.top_edge + top + dy,
        };
        child_candidates = translated_child_oof_candidates(&output, location);
        commit_child_layout(tree, node, &output, location, geometry.width);
    }
    BlockChild {
        oof_candidates: child_candidates,
        top,
        next_y: top + output.size.height,
        pending: CollapsibleMarginSet::from_margin(margin.bottom),
        // The box contains its own floats.
        floats_bottom: f32::NEG_INFINITY,
        // A box that establishes a formatting context keeps its children's
        // margins, but its own still collapses with the ones above it.
        // Specifying clear introduces no clearance without relevant floats.
        top_margin: (!separated).then_some(top_margin),
        collapses_through: false,
        first_baseline: output.baselines.first.map(|baseline| top + baseline),
        last_baseline: output
            .baselines
            .last_or_first()
            .map(|baseline| top + baseline),
        marker_leading: gap,
        marker: marker_height.filter(|_| output.baselines.first.is_some()),
    }
}

/// The input that lays out a block child that establishes a formatting
/// context `width` wide, in a slot that leaves `stretch` for an `auto` width.
fn formatting_context_inputs(
    geometry: &FlowGeometry,
    run_mode: RunMode,
    width: f32,
    stretch: f32,
) -> LayoutInput {
    LayoutInput {
        run_mode,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width: Some(width),
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: true,
            height: true,
        },
        parent_size: Size {
            width: Some(geometry.width),
            height: geometry.definite_height,
        },
        available_space: Size {
            width: AvailableSpace::Definite(stretch),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    }
}

/// The size of the root's content box that a horizontal block child's
/// percentages resolve against.
fn parent_size_of(geometry: &FlowGeometry) -> Size<Option<f32>> {
    Size {
        width: Some(geometry.width),
        height: geometry.definite_height,
    }
}

/// The border-box height of the horizontal block child `node` of a vertical
/// root, when its height is not a length: the extent of its content at the
/// `width` it is laid out at. The child is an orthogonal flow, so its height
/// is its block size, not the inline size of the root that a child of the
/// root's own writing mode fills (CSS Writing Modes 4 §7.3). `None` for a
/// child that flows vertically.
fn orthogonal_content_height(
    tree: &mut LayoutSession<'_>,
    node: usize,
    width: Option<f32>,
    parent_size: Size<Option<f32>>,
    shares_context: bool,
) -> Option<OwnWidth> {
    if crate::layout::dispatch::used_writing_mode(tree, node).is_vertical() {
        return None;
    }
    let inputs = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size {
            width,
            height: None,
        },
        known_dimensions_are_definite: Size {
            width: width.is_some(),
            height: false,
        },
        parent_size,
        available_space: Size {
            width: width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line {
            start: shares_context,
            end: shares_context,
        },
    };
    let output = tree.compute_child_layout_with_block_ctx(NodeId::from(node), inputs, None);
    Some(OwnWidth::Fixed(output.size.height))
}

/// The width of the orthogonal flow `node`, a horizontal child of a vertical
/// root, when its `width` is `auto` or `fit-content`, the fit-content width in
/// `room`, the root's content width less the margins of the child, when that
/// is definite; when it is `min-content`, the min-content width. `None` when
/// the child does not take its width from its content: it has a length,
/// percentage or `max-content` width, or is not a horizontal box in flow.
fn orthogonal_fit_content_width(
    tree: &mut LayoutSession<'_>,
    node: usize,
    room: Option<f32>,
    parent_size: Size<Option<f32>>,
) -> Option<f32> {
    let node_id = NodeId::from(node);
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
            width: room.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: AvailableSpace::MaxContent,
        },
        vertical_margins_are_collapsible: Line::FALSE,
    };
    with_orthogonal_fit_content(tree, node_id, inputs, |tree, probe| {
        tree.compute_child_layout(node_id, probe)
    })
    .known_dimensions
    .width
}

/// The border-box width of the float or atomic inline `node`, a paragraph root
/// or a flex or grid container in a horizontal paragraph, when its `width` is
/// `min-content` or `max-content`: the size the keyword measures, within the
/// `min-width` and `max-width` of the box. `None` for any other `width`, which
/// the box takes from the `available` room by shrinking to fit it (CSS 2.1
/// §10.3.5).
///
/// Such a box reads its `width` as `auto`, so the width is measured here and
/// handed to it as a known size.
fn keyword_width(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: &FlowGeometry,
    available: f32,
) -> Option<f32> {
    let root = &tree.nodes[node];
    if !(root.is_ifc_root() || root.display().is_flex_or_grid_container()) {
        return None;
    }
    let width = tree.physical_style(node).size().width.expand();
    if !matches!(
        width,
        ExpandedDimension::MinContent | ExpandedDimension::MaxContent
    ) {
        return None;
    }
    let own = content_keyword_width(tree, node, true, parent_size_of(geometry))?;
    Some(clamp_block_width(
        tree,
        node,
        geometry.width,
        own.at(available),
    ))
}

/// The border-box width a block child's own size gives along one axis, before
/// the room the root leaves it is known.
#[derive(Clone, Copy)]
enum OwnWidth {
    /// A length or percentage, or the `min-content` or `max-content` size.
    Fixed(f32),
    /// `fit-content`: the room the root leaves the child, but at least its
    /// `min-content` and at most its `max-content` size (CSS Sizing 3 §3.1.1).
    Fit { min: f32, max: f32 },
}

impl OwnWidth {
    /// The width in `stretch`, the room the root leaves the child.
    fn at(self, stretch: f32) -> f32 {
        match self {
            Self::Fixed(width) => width,
            Self::Fit { min, max } => max.min(min.max(stretch)),
        }
    }
}

/// The border-box width a horizontal block child's own `width` gives: a length
/// or percentage, else the size its sizing keyword measures (see
/// [`content_keyword_width`]), or the fit-content size of a button or of a
/// replaced element whose automatic size may shrink; `None` for another
/// `auto`.
fn own_inline_width(
    tree: &mut LayoutSession<'_>,
    node: usize,
    geometry: &FlowGeometry,
) -> Option<OwnWidth> {
    used_block_width(tree, node, geometry.width)
        .map(OwnWidth::Fixed)
        .or_else(|| content_keyword_width(tree, node, true, parent_size_of(geometry)))
}

/// The border-box size of the block child `node` along the physical axis its
/// `min-content`, `max-content` or `fit-content` keyword sizes, measured the
/// way the parent's block algorithm measures such a child (CSS Sizing 3
/// §5.1); `None` when the size there is not such a keyword. `horizontal`
/// names the width; otherwise it is the height, the inline size of a vertical
/// root's children.
///
/// `fit-content` is built from the `min-content` and `max-content` measures,
/// which do not depend on the room the root leaves the child. A float beside
/// the child changes that room, so the search for a place beside floats
/// measures the child once.
fn content_keyword_width(
    tree: &mut LayoutSession<'_>,
    node: usize,
    horizontal: bool,
    parent_size: Size<Option<f32>>,
) -> Option<OwnWidth> {
    let size = tree.physical_style(node).size();
    // A flex or grid container in a vertical writing mode keeps its height
    // keyword apart from the horizontal layout fallback, as a vertical
    // paragraph does.
    let keyword = if horizontal {
        size.width
    } else if matches!(
        tree.nodes[node].formatting_context,
        crate::node::FormattingContext::Flex | crate::node::FormattingContext::Grid
    ) && crate::layout::dispatch::used_writing_mode(tree, node).is_vertical()
    {
        tree.vertical_box_height(node)
    } else {
        tree.vertical_ifc_height(node)
    };
    // A percentage against an indefinite size leaves no room, which sizes the
    // child like `auto`.
    let basis = if horizontal {
        parent_size.width
    } else {
        parent_size.height
    };
    let room = fit_content_room(tree, node, keyword.expand(), basis, horizontal);
    // The `auto` inline size of a button is its fit-content size, where it is
    // block-level too, as is that of a replaced element whose automatic size
    // may shrink, which does not stretch to the room it is given (CSS 2.1
    // §10.3.4) unless `justify-self: stretch` asks it to; the block algorithm
    // sizes both the same way. So is the `auto` inline size of a block that
    // `justify-self` places at a position (CSS Box Alignment 3 §6.1).
    let fits_auto = keyword.expand() == ExpandedDimension::Auto
        && (tree.nodes[node].fits_content_when_block_level()
            || (tree
                .query_style(node, ReadRole::BlockContainer)
                .is_compressible_replaced()
                && !block_flow::justify_stretches_child(tree, node))
            || block_flow::justify_fits_content(tree, node));
    let mut measure = |along: AvailableSpace| {
        let (width, height) = if horizontal {
            (along, AvailableSpace::MaxContent)
        } else {
            (AvailableSpace::MaxContent, along)
        };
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
            available_space: Size { width, height },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let output = tree.compute_child_layout_with_block_ctx(NodeId::from(node), inputs, None);
        if horizontal {
            output.size.width
        } else {
            output.size.height
        }
    };
    match keyword.expand() {
        ExpandedDimension::MinContent => Some(OwnWidth::Fixed(measure(AvailableSpace::MinContent))),
        ExpandedDimension::MaxContent => Some(OwnWidth::Fixed(measure(AvailableSpace::MaxContent))),
        ExpandedDimension::FitContent => Some(OwnWidth::Fit {
            min: measure(AvailableSpace::MinContent),
            max: measure(AvailableSpace::MaxContent),
        }),
        ExpandedDimension::Auto if fits_auto => Some(OwnWidth::Fit {
            min: measure(AvailableSpace::MinContent),
            max: measure(AvailableSpace::MaxContent),
        }),
        // The limit stands in for the room the root leaves the child.
        ExpandedDimension::FitContentPx(_)
        | ExpandedDimension::FitContentPercent(_)
        | ExpandedDimension::FitContentCalc(_) => room.map(|room| {
            OwnWidth::Fixed(
                OwnWidth::Fit {
                    min: measure(AvailableSpace::MinContent),
                    max: measure(AvailableSpace::MaxContent),
                }
                .at(room),
            )
        }),
        _ => None,
    }
}

/// The border-box width a block child's own `width` gives, resolved against
/// the root's content width the way taffy's block algorithm resolves the size
/// of an in-flow item; `None` for `auto`.
fn used_block_width(tree: &LayoutSession<'_>, node: usize, basis: f32) -> Option<f32> {
    used_block_width_with_edge_basis(tree, node, Some(basis), basis)
}

/// As [`used_block_width`], with the percentage of the width resolved against
/// `dimension_basis`, as `auto` when that is `None`, and the percentages of
/// the padding and border against `edge_basis`.
fn used_block_width_with_edge_basis(
    tree: &LayoutSession<'_>,
    node: usize,
    dimension_basis: Option<f32>,
    edge_basis: f32,
) -> Option<f32> {
    tree.physical_style(node)
        .size()
        .width
        .maybe_resolve(dimension_basis)
        .map(|width| width + box_sizing_adjustment(tree, node, edge_basis))
}

/// `width` clamped by the block child's own `min-width` and `max-width`,
/// resolved like [`used_block_width`].
fn clamp_block_width(tree: &LayoutSession<'_>, node: usize, basis: f32, width: f32) -> f32 {
    clamp_block_width_with_edge_basis(tree, node, Some(basis), basis, width)
}

/// As [`clamp_block_width`], with percentage limits of `dimension_basis`: a
/// percentage `min-width` or `max-width` of an indefinite basis, `None`,
/// limits nothing.
fn clamp_block_width_with_edge_basis(
    tree: &LayoutSession<'_>,
    node: usize,
    dimension_basis: Option<f32>,
    edge_basis: f32,
    width: f32,
) -> f32 {
    let style = tree.physical_style(node);
    let adjustment = box_sizing_adjustment(tree, node, edge_basis);
    let min = style
        .min_size()
        .width
        .maybe_resolve(dimension_basis)
        .map(|min| min + adjustment);
    let max = style
        .max_size()
        .width
        .maybe_resolve(dimension_basis)
        .map(|max| max + adjustment);
    let width = max.map_or(width, |max| width.min(max));
    min.map_or(width, |min| width.max(min))
}

fn used_block_height(tree: &LayoutSession<'_>, node: usize, basis: f32) -> Option<f32> {
    tree.physical_style(node)
        .size()
        .height
        .maybe_resolve(Some(basis))
        .map(|height| height + box_sizing_height_adjustment(tree, node, basis))
}

/// Run `f`, a layout of the vertical child `node`, telling it the sizes
/// `keywords` its keyword `min-height` and `max-height` stand for when the
/// root resolved any.
fn with_parent_inline_limits<R>(
    tree: &mut LayoutSession<'_>,
    node: usize,
    keywords: (Option<f32>, Option<f32>),
    f: impl FnOnce(&mut LayoutSession<'_>) -> R,
) -> R {
    if keywords == (None, None) {
        return f(tree);
    }
    crate::layout::dispatch::content_limits::with_inline_limits_from_parent(tree, node, keywords, f)
}

/// `height` within the `min-height` and `max-height` of `node`, as border-box
/// sizes against the `basis` their percentages refer to, the minimum winning
/// over the maximum. `keywords` are the border-box sizes a keyword
/// `min-height` and `max-height` stand for, which take the place of those
/// sizes.
fn clamp_block_height_within(
    tree: &LayoutSession<'_>,
    node: usize,
    basis: f32,
    height: f32,
    keywords: (Option<f32>, Option<f32>),
) -> f32 {
    let style = tree.physical_style(node);
    let adjustment = box_sizing_height_adjustment(tree, node, basis);
    let min = style
        .min_size()
        .height
        .maybe_resolve(Some(basis))
        .map(|min| min + adjustment)
        .or(keywords.0);
    let max = style
        .max_size()
        .height
        .maybe_resolve(Some(basis))
        .map(|max| max + adjustment)
        .or(keywords.1);
    let height = max.map_or(height, |max| height.min(max));
    min.map_or(height, |min| height.max(min))
}

/// What a `content-box` size needs added to become a border-box size.
pub(crate) fn box_sizing_adjustment(tree: &LayoutSession<'_>, node: usize, basis: f32) -> f32 {
    if tree.physical_style(node).box_sizing() != BoxSizing::ContentBox {
        return 0.0;
    }
    horizontal_padding_border(tree, node, basis)
}

/// The padding and border of a box across its width, whatever its
/// `box-sizing`: the narrowest a border box can be.
pub(crate) fn horizontal_padding_border(tree: &LayoutSession<'_>, node: usize, basis: f32) -> f32 {
    let style = tree.physical_style(node);
    let padding = style.padding().resolve_or_zero(Some(basis));
    let border = style.border().resolve_or_zero(Some(basis));
    padding.left + padding.right + border.left + border.right
}

/// The padding and border of a box down its height, whatever its
/// `box-sizing`: the shortest a border box can be.
fn vertical_padding_border(tree: &LayoutSession<'_>, node: usize, basis: f32) -> f32 {
    let style = tree.physical_style(node);
    let padding = style.padding().resolve_or_zero(Some(basis));
    let border = style.border().resolve_or_zero(Some(basis));
    padding.top + padding.bottom + border.top + border.bottom
}

pub(crate) fn box_sizing_height_adjustment(
    tree: &LayoutSession<'_>,
    node: usize,
    basis: f32,
) -> f32 {
    let style = tree.physical_style(node);
    if style.box_sizing() != BoxSizing::ContentBox {
        return 0.0;
    }
    let padding = style.padding().resolve_or_zero(Some(basis));
    let border = style.border().resolve_or_zero(Some(basis));
    padding.top + padding.bottom + border.top + border.bottom
}

/// Store the final layout of every atomic inline at its fragment in the
/// accepted lines.
/// Truncate the performed lines for `text-overflow: ellipsis` before the
/// boxes on them are placed, so placement sees what remains on each line.
fn truncate_for_text_overflow(
    tree: &mut LayoutSession<'_>,
    root: &IfcRoot,
    lines: &mut std::sync::Arc<Vec<shodo::Line>>,
    width: f32,
) {
    if !root.ellipsis {
        return;
    }
    with_state(tree, |state| {
        super::flow::truncate_lines(root, lines, &mut state.layout_cx, width);
    });
}

/// Mark the atomic inlines an ellipsis removed from their lines, and clear
/// the mark on those still on a line, so paint skips only hidden ones.
fn hide_truncated_atomics(
    tree: &mut LayoutSession<'_>,
    lines: &[shodo::Line],
    outputs: &[(usize, LayoutOutput)],
) {
    if outputs.is_empty() {
        return;
    }
    let mut on_a_line = HashSet::with_capacity(outputs.len());
    for_each_atomic(lines, |atomic, _, _| {
        #[cfg(test)]
        crate::layout::test_support::IFC_ATOMIC_VISIBILITY_STEPS
            .with(|steps| steps.set(steps.get() + 1));
        on_a_line.insert(atomic.node.0 as usize);
    });
    for &(node, _) in outputs {
        #[cfg(test)]
        crate::layout::test_support::IFC_ATOMIC_VISIBILITY_STEPS
            .with(|steps| steps.set(steps.get() + 1));
        tree.nodes[node].flags.set(
            crate::node::NodeFlags::HIDDEN_BY_TEXT_OVERFLOW,
            !on_a_line.contains(&node),
        );
    }
}

fn place_atomics(
    tree: &mut LayoutSession<'_>,
    lines: &[shodo::Line],
    outputs: &[(usize, LayoutOutput)],
    geometry: FlowGeometry,
    rtl: bool,
) -> OofCandidates {
    let mut candidates = OofCandidates::new();
    if outputs.is_empty() {
        return candidates;
    }
    let mut outputs_by_node = HashMap::with_capacity(outputs.len());
    for (node, output) in outputs {
        #[cfg(test)]
        crate::layout::test_support::IFC_ATOMIC_OUTPUT_LOOKUP_STEPS
            .with(|steps| steps.set(steps.get() + 1));
        outputs_by_node.entry(*node).or_insert(output);
    }
    for_each_atomic(lines, |atomic, line_top, placement| {
        let node = atomic.node.0 as usize;
        #[cfg(test)]
        crate::layout::test_support::IFC_ATOMIC_OUTPUT_LOOKUP_STEPS
            .with(|steps| steps.set(steps.get() + 1));
        if let Some(output) = outputs_by_node.get(&node).copied() {
            // The fragment is relative to the line's top and the content-box
            // start; the layout is relative to the root's border box. A
            // relatively positioned atomic is drawn offset from that place,
            // which taffy's layout location carries for inline-level boxes.
            let (dx, dy) = relative_inset(
                tree,
                node,
                relative_width(&geometry),
                relative_height(&geometry),
                geometry.axes,
            );
            // An atomic in a ruby annotation is placed with its annotation.
            let rect = placed(atomic.border_rect, line_top, placement);
            // The rectangle is logical: its inline axis runs along the line
            // and its block axis across the lines, which a vertical paragraph
            // draws down and from the right (or left) edge. A right-to-left
            // line runs from the far edge, so its inline axis is mirrored
            // inside the content box.
            let mut size = geometry.content_size;
            if geometry.axes.writing_mode() == WritingMode::HorizontalTb {
                size.width = geometry.width;
            }
            let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
            let physical = IfcAxes::new(geometry.axes.writing_mode(), direction).rect(size, rect);
            let location = Point {
                x: geometry.edges.0 + physical.x + dx,
                y: geometry.insets.top + physical.y + dy,
            };
            let mut child_candidates = translated_child_oof_candidates(output, location);
            candidates.append(&mut child_candidates);
            commit_child_layout(tree, node, output, location, geometry.width);
        }
    });
    candidates
}

/// Move the atomic inlines of lines that were split into columns to the
/// column of their line. [`place_atomics`] puts every atomic where the lines
/// stand in one tall column; each range of `fragments` starts its first line
/// at the top of its column, at the column's inline offset, the way the text
/// lines of the range are drawn. Only the `boxes` of the root are moved: the
/// other atomics of its lines are drawn with the lines.
pub(crate) fn move_atomics_to_columns(
    tree: &mut LayoutSession<'_>,
    boxes: &[IfcBox],
    lines: &[shodo::Line],
    fragments: &[crate::node::MulticolTextFragment],
) {
    let box_nodes: HashSet<usize> = boxes.iter().map(|box_| box_.node).collect();
    for fragment in fragments {
        let dx = fragment.x;
        let dy = fragment.y - lines[fragment.line_start].block_offset();
        // The atomics in a ruby annotation go with the line of their ruby.
        for_each_atomic(
            &lines[fragment.line_start..fragment.line_end],
            |atomic, _, _| {
                let node = atomic.node.0 as usize;
                if box_nodes.contains(&node) {
                    let mut layout = tree.nodes[node].layout;
                    layout.location.x += dx;
                    layout.location.y += dy;
                    tree.set_unrounded_layout(NodeId::from(node), &layout);
                }
            },
        );
    }
}

/// The atomic inlines of the root's `boxes` with the range of `fragments`
/// that holds the line each one sits on, in the order of the ranges. An atomic
/// in a ruby annotation sits on the line of its ruby.
pub(crate) fn atomic_fragments(
    boxes: &[IfcBox],
    lines: &[shodo::Line],
    fragments: &[crate::node::MulticolTextFragment],
) -> Vec<(usize, crate::node::MulticolTextFragment)> {
    let box_nodes: HashSet<usize> = boxes.iter().map(|box_| box_.node).collect();
    let mut placed = Vec::new();
    for fragment in fragments {
        let end = fragment.line_end.min(lines.len());
        let start = fragment.line_start.min(end);
        for_each_atomic(&lines[start..end], |atomic, _, _| {
            let node = atomic.node.0 as usize;
            if box_nodes.contains(&node) {
                placed.push((node, *fragment));
            }
        });
    }
    placed
}

/// The root's content height as the basis of a percentage `top` or
/// `bottom`, when it is definite.
fn relative_height(geometry: &FlowGeometry) -> Option<f32> {
    if geometry.axes.writing_mode() == WritingMode::HorizontalTb {
        geometry.definite_height
    } else {
        Some(geometry.content_size.height)
    }
}

/// The width the horizontal percentage offsets of a relatively positioned box
/// refer to: the content width of a horizontal root, and the block size of a
/// vertical one when that is definite. While the content of a vertical root
/// decides its width, a percentage offset computes to `auto`.
fn relative_width(geometry: &FlowGeometry) -> Option<f32> {
    if geometry.axes.writing_mode() == WritingMode::HorizontalTb {
        Some(geometry.content_size.width)
    } else {
        geometry.vertical_width
    }
}

/// The offset of a relatively positioned box (CSS 2.1 9.4.3): of opposing
/// insets the one on the start side of the root's `axes` wins, percentages
/// are of `basis`, the root's width when that is definite, and of its
/// `height` when that is definite (otherwise a percentage computes to `auto`).
/// `(0, 0)` for a box in normal position.
fn relative_inset(
    tree: &LayoutSession<'_>,
    node: usize,
    basis: Option<f32>,
    height: Option<f32>,
    axes: IfcAxes,
) -> (f32, f32) {
    let inset = tree.physical_style(node).inset();
    // A sticky box keeps its place in the line; the painter applies its
    // offset (see `layout::sticky`).
    if tree.nodes[node].layout_position() != Position::Relative
        || inset.left.is_auto()
            && inset.right.is_auto()
            && inset.top.is_auto()
            && inset.bottom.is_auto()
    {
        return (0.0, 0.0);
    }
    let horizontal = |value: LengthPercentageAuto| value.maybe_resolve(basis);
    let vertical = |value: LengthPercentageAuto| value.maybe_resolve(height);
    let (right_wins, bottom_wins) =
        super::style::inset_precedence(axes.writing_mode(), axes.direction() == Direction::Rtl);
    let left = horizontal(inset.left);
    let right = horizontal(inset.right).map(|right| -right);
    let dx = if right_wins {
        right.or(left)
    } else {
        left.or(right)
    }
    .unwrap_or(0.0);
    let top = vertical(inset.top);
    let bottom = vertical(inset.bottom).map(|bottom| -bottom);
    let dy = if bottom_wins {
        bottom.or(top)
    } else {
        top.or(bottom)
    }
    .unwrap_or(0.0);
    (dx, dy)
}

/// The baseline of a single-line text control from its border-box
/// block-start edge, for a border box of `size`. The control centers its
/// line of text in its content box, and its baseline is that of the line,
/// whatever its overflow. `basis` is the width the percentages of the box's
/// edges resolve against.
pub(crate) fn text_control_baseline(
    tree: &LayoutSession<'_>,
    node: usize,
    size: Size<f32>,
    basis: Option<f32>,
) -> Option<f32> {
    use raikiri_style::property::WritingMode as Item;
    let (line, baseline) = tree.nodes[node].text_control_line()?;
    let style = tree.physical_style(node);
    let edges = style.padding().resolve_or_zero(basis) + style.border().resolve_or_zero(basis);
    // The line's over edge, which `baseline` is measured from, faces the
    // block-start edge in every mode but `vertical-lr`, where it faces the
    // block-end edge.
    let (start, end, size, from_over) = match crate::layout::dispatch::used_writing_mode(tree, node)
    {
        Item::HorizontalTb => (edges.top, edges.bottom, size.height, true),
        Item::VerticalLr => (edges.left, edges.right, size.width, false),
        Item::SidewaysLr => (edges.left, edges.right, size.width, true),
        _ => (edges.right, edges.left, size.width, true),
    };
    let baseline = if from_over { baseline } else { line - baseline };
    Some(start + (size - start - end - line) / 2.0 + baseline)
}

/// The baseline of an atomic inline from its border-box block-start edge, if
/// it has one. An inline-block that is a scroll container has none: it sits
/// on its bottom margin edge (CSS 2.1 10.8.1). `overflow: clip` does not make
/// a scroll container (CSS Overflow 3 §3.1). `basis` is the width the
/// percentages of the box's edges resolve against.
fn atomic_baseline(
    tree: &LayoutSession<'_>,
    node: usize,
    output: &LayoutOutput,
    basis: f32,
) -> Option<f32> {
    // Layout containment hides the line: the box then sits on its bottom
    // margin edge, like any box without a baseline (CSS Contain 2 §3.2).
    if !crate::layout::dispatch::exports_no_baseline(tree, node)
        && let Some(baseline) = text_control_baseline(tree, node, output.size, Some(basis))
    {
        return Some(baseline);
    }
    let overflow = tree.physical_style(node).overflow();
    let scrolls = |overflow| !matches!(overflow, Overflow::Visible | Overflow::Clip);
    if scrolls(overflow.x) || scrolls(overflow.y) {
        return None;
    }
    output.baselines.first
}

/// The distance from the line-over edge of an atomic inline's margin box to
/// its first baseline, for a paragraph in `paragraph` mode. `from_start` is
/// the baseline's distance from the border box's block-start edge in the
/// atomic's own `item` mode, and `width` its physical border-box width.
///
/// Line-over is the physical right edge in vertical-rl and vertical-lr and
/// the left edge in sideways-lr, whichever way the block axis runs. An
/// atomic whose lines are not oriented and stacked like the paragraph's, such
/// as an orthogonal one or one whose block axis runs the other way, has no
/// baseline to share and sits on its margin box's line-under edge.
fn baseline_from_line_over(
    paragraph: WritingMode,
    item: raikiri_style::property::WritingMode,
    width: f32,
    margin: Edges<f32>,
    from_start: f32,
) -> Option<f32> {
    use raikiri_style::property::WritingMode as Item;
    match (paragraph, item) {
        (WritingMode::HorizontalTb, _) => Some(margin.top + from_start),
        (
            WritingMode::VerticalRl | WritingMode::SidewaysRl,
            Item::VerticalRl | Item::SidewaysRl,
        ) => Some(margin.right + from_start),
        (WritingMode::VerticalLr, Item::VerticalLr) => Some(margin.right + width - from_start),
        (WritingMode::SidewaysLr, Item::SidewaysLr) => Some(margin.left + from_start),
        _ => None,
    }
}

/// Place a float in the context at the line offset `y` and, when performing
/// layout, store its position. Returns the top of the placed margin box from
/// the content-box top.
pub(crate) fn commit_float(
    tree: &mut LayoutSession<'_>,
    ctx: &mut BlockContext<'_>,
    float: TentativeFloat,
    y: f32,
    geometry: FlowGeometry,
    perform: bool,
    adjoins_top_margin: bool,
) -> (f32, OofCandidates) {
    let mut oof_candidates = OofCandidates::new();
    if tree
        .forced_break_clearance
        .binary_search(&float.node)
        .is_ok()
    {
        ctx.record_page_start_float_floor(float.clear);
    }
    // The context measures block offsets from the border-box top.
    let line_top = geometry.top_edge + y;
    let position = ctx.place_floated_box(
        float.margin_box,
        tree.context
            .float_resumptions
            .pushed_float_top(float.node)
            .into_iter()
            .chain(tree.context.float_resumptions.break_top(float.node))
            .fold(line_top, f32::max),
        float.direction,
        float.clear,
        adjoins_top_margin,
    );
    // The boxes after a float that starts a page beside an earlier float
    // running on onto it line up beside it there.
    if tree
        .context
        .float_resumptions
        .break_top(float.node)
        .is_some()
    {
        ctx.set_page_start_float_floor(position.y);
    }
    if let Some(extent) = tree.context.float_resumptions.line_extent(float.node) {
        ctx.extend_float_for_lines(position, float.margin_box, float.direction, extent);
    }
    if let Some(shape) = float.shape {
        ctx.shape_last_float(shape);
    }
    if perform {
        let (x, y) = if geometry.axes.writing_mode() == WritingMode::HorizontalTb {
            (position.x, position.y)
        } else {
            // FloatContext reports offsets from the line-left edge, the top
            // of the inline axis or the bottom in `sideways-lr`; the converter
            // expects an offset from inline-start, which is the line-left edge
            // in `ltr` and the line-right one in `rtl`.
            let inline_start = if geometry.axes.direction() == Direction::Rtl {
                geometry.axes.inline_extent(geometry.border_box_size())
                    - position.x
                    - float.margin_box.width
            } else {
                position.x
            };
            let physical = geometry.axes.rect(
                geometry.border_box_size(),
                shodo::geometry::LogicalRect {
                    inline_start,
                    block_start: position.y,
                    inline_size: float.margin_box.width,
                    block_size: float.margin_box.height,
                },
            );
            (physical.x, physical.y)
        };
        let location = Point {
            x: x + float.margin.left,
            y: y + float.margin.top,
        };
        let mut child_candidates = translated_child_oof_candidates(&float.output, location);
        oof_candidates.append(&mut child_candidates);
        commit_child_layout(tree, float.node, &float.output, location, geometry.width);
    }
    (position.y - geometry.top_edge, oof_candidates)
}

/// Store the final layout of a child that the ifc root laid out itself.
///
/// `location` is the border-box position relative to the ifc root's border
/// box. `output` is what the child's layout returned. `basis` is the root's
/// content inline size, used to resolve the child's percentage margins,
/// padding, and border.
pub(crate) fn commit_child_layout(
    tree: &mut LayoutSession<'_>,
    node: usize,
    output: &LayoutOutput,
    location: Point<f32>,
    basis: f32,
) {
    let edges = session_edges(tree, node, basis);
    commit_child_layout_with_edges(tree, node, output, location, edges);
}

/// The border, padding and margin of a box, resolved against one basis.
#[derive(Clone, Copy)]
pub(crate) struct BoxEdges {
    border: Edges<f32>,
    padding: Edges<f32>,
    margin: Edges<f32>,
}

impl BoxEdges {
    /// A box with no edges.
    pub(crate) const ZERO: Self = Self {
        border: Edges::ZERO,
        padding: Edges::ZERO,
        margin: Edges::ZERO,
    };

    /// The edges `style` states, with percentages of `basis` and `auto`
    /// margins as zero.
    pub(crate) fn of(style: &raikiri_layout_style::LayoutStyleView<'_>, basis: f32) -> Self {
        Self {
            border: style.border().resolve_or_zero(Some(basis)),
            padding: style.padding().resolve_or_zero(Some(basis)),
            margin: style
                .margin()
                .map(|margin| margin.resolve(Some(basis)).unwrap_or(0.0)),
        }
    }
}

/// The edges of `node` as the layout session reads its style.
pub(crate) fn session_edges(tree: &LayoutSession<'_>, node: usize, basis: f32) -> BoxEdges {
    BoxEdges::of(&tree.physical_style(node), basis)
}

/// [`commit_child_layout`] for a caller that has read the child's edges.
pub(crate) fn commit_child_layout_with_edges(
    tree: &mut LayoutSession<'_>,
    node: usize,
    output: &LayoutOutput,
    location: Point<f32>,
    edges: BoxEdges,
) {
    let layout = BoxLayout {
        order: tree.nodes[node].layout.order,
        location,
        size: output.size,
        scrollable_overflow_rect: output.scrollable_overflow_rect,
        scrollbar_size: Size::ZERO,
        border: edges.border,
        padding: edges.padding,
        margin: edges.margin,
    };
    tree.set_unrounded_layout(NodeId::from(node), &layout);
}

/// Whether `line` holds text or an atomic inline ahead of the anchor at
/// `position` along it. The fragments come in visual order and are compared by
/// their inline position, as Chromium decides it for text that bidi reorders:
/// a block-level box that comes after reversed text in the source but lies
/// before it on the line starts the line.
fn content_precedes_anchor(line: &shodo::Line, position: f32) -> bool {
    // Positions are snapped to 1/64 px by the line engine.
    const SLACK: f32 = 1.0 / 32.0;
    line.fragments().any(|fragment| match fragment {
        shodo::Fragment::GlyphRun(run) => {
            run.inline_size() > 0.0 && run.inline_start() + run.inline_size() <= position + SLACK
        }
        shodo::Fragment::Atomic(atomic) => {
            atomic.margin_rect.inline_start + atomic.margin_rect.inline_size <= position + SLACK
        }
        _ => false,
    })
}

/// Whether an anchor at `position` along `line` lies at an odd embedding level,
/// where text reads right to left.
///
/// The level of an anchor is not reported. A neutral takes the direction of
/// the text on both of its sides when they agree and that of the paragraph
/// otherwise (UAX 9, N1 and N2), so the runs next to the anchor tell it: when
/// the levels of the runs on both sides have one parity, the anchor has it
/// too. The paragraph direction decides when the anchor has a run on one side
/// only, or two runs of different parity at its sides.
fn anchor_has_odd_level(line: &shodo::Line, position: f32, paragraph_rtl: bool) -> bool {
    // Positions are snapped to 1/64 px by the line engine.
    const SLACK: f32 = 1.0 / 32.0;
    // The nearest run on each side, with its distance from the anchor.
    let mut before: Option<(f32, u8)> = None;
    let mut after: Option<(f32, u8)> = None;
    let runs = line.fragments().filter_map(|fragment| match fragment {
        shodo::Fragment::GlyphRun(run) if run.inline_size() > 0.0 => Some(run),
        _ => None,
    });
    for run in runs {
        let end = run.inline_start() + run.inline_size();
        let (side, gap) = if end <= position + SLACK {
            (&mut before, position - end)
        } else {
            (&mut after, run.inline_start() - position)
        };
        if side.is_none_or(|(nearest, _)| gap < nearest) {
            *side = Some((gap, run.bidi_level()));
        }
    }
    match (before, after) {
        (Some((_, before)), Some((_, after))) if before % 2 == after % 2 => before % 2 == 1,
        _ => paragraph_rtl,
    }
}

/// The out-of-flow anchors in the ruby annotations of `line`, and in the
/// annotations nested in them, with their positions placed in `line`: a box
/// anchored in an annotation takes its static position from the annotation's
/// line, mapped to the paragraph's line of its ruby. Each comes with whether
/// it has an odd bidi level, which the text of the annotation decides.
pub(super) fn annotation_anchors(line: &shodo::Line) -> Vec<(shodo::AnchorFragment, bool)> {
    let mut anchors = Vec::new();
    let mut pending: Vec<_> = line
        .fragments()
        .filter_map(|fragment| match fragment {
            shodo::Fragment::RubyAnnotation(annotation) => Some((
                annotation,
                Placement::IDENTITY.annotation(annotation.transform(), line.block_offset()),
            )),
            _ => None,
        })
        .collect();
    pending.reverse();
    while let Some((annotation, placement)) = pending.pop() {
        let inner = annotation.line();
        let mut nested = Vec::new();
        for fragment in inner.fragments() {
            match fragment {
                shodo::Fragment::OutOfFlowAnchor(anchor) => {
                    let (inline, block) =
                        placement.apply(anchor.inline_position, anchor.block_offset);
                    let rtl = inner.used_direction() == Direction::Rtl;
                    let odd = anchor_has_odd_level(inner, anchor.inline_position, rtl);
                    let anchor = shodo::AnchorFragment {
                        inline_position: inline,
                        block_offset: block,
                        ..anchor
                    };
                    anchors.push((anchor, odd));
                }
                shodo::Fragment::RubyAnnotation(annotation) => nested.push((
                    annotation,
                    placement.annotation(annotation.transform(), inner.block_offset()),
                )),
                _ => {}
            }
        }
        pending.extend(nested.into_iter().rev());
    }
    anchors
}

pub(crate) fn find_oof_anchor(doc: &Document, lines: &IfcLines, node: usize) -> Option<OofAnchor> {
    let mut places = AnchorPlaces::new(doc, &lines.lines);
    for (index, line) in lines.lines.iter().enumerate() {
        if let Some((anchor, odd)) = annotation_anchors(line)
            .into_iter()
            .find(|(anchor, _)| anchor.node.0 as usize == node)
        {
            let (line, position, _) = places.place(index, false, false, anchor);
            return Some((line, position, Some(odd)));
        }
        let mut leading = true;
        for (at, fragment) in line.fragments().enumerate() {
            #[cfg(test)]
            tests::OOF_ANCHOR_VISITS.with(|count| count.set(count.get() + 1));
            match fragment {
                shodo::Fragment::OutOfFlowAnchor(anchor) if anchor.node.0 as usize == node => {
                    let trailing = (at + 1..line.fragments().len())
                        .filter_map(|later| line.fragment(later))
                        .all(|later| !holds_content(&later));
                    let leading = anchors_leading_in_text(line).map_or(leading, |counts| {
                        anchor_leads_in_text(doc, line, node, counts)
                    });
                    return Some(places.place(index, leading, trailing, anchor));
                }
                fragment => leading &= !starts_content(&fragment),
            }
        }
    }
    None
}

/// How many of the anchors of `line` come before all of its content in
/// logical order, and how many anchors it holds, when the order of its
/// fragments does not tell: on a line that reads right to left in part or
/// throughout, the fragments are in visual order. `None` when the fragments
/// tell, or when the text cannot: an atomic inline shares the object
/// replacement character of the anchors, or an inline box starts on the line.
fn anchors_leading_in_text(line: &shodo::Line) -> Option<(usize, usize)> {
    if line.used_direction() == Direction::Ltr && !reads_against(line) {
        return None;
    }
    let mut anchors = 0;
    for fragment in line.fragments() {
        match fragment {
            shodo::Fragment::OutOfFlowAnchor(_) => anchors += 1,
            shodo::Fragment::Atomic(_) => return None,
            shodo::Fragment::InlineBox(piece) if piece.has_start_edge => return None,
            _ => {}
        }
    }
    // Spaces at the start of a line are content: only preserved ones stay.
    let text = line.text().get(line.text_range()).unwrap_or_default();
    let first = text
        .chars()
        .take_while(|&c| c == '\u{FFFC}' || is_bidi_control(c))
        .filter(|&c| c == '\u{FFFC}')
        .count();
    Some((first, anchors))
}

/// Whether the anchor of `node` comes before all the content of `line` in
/// logical order, given what [`anchors_leading_in_text`] found for the line.
/// The anchors that lead are the first ones in tree order, as the text of a
/// line follows the tree.
fn anchor_leads_in_text(
    doc: &Document,
    line: &shodo::Line,
    node: usize,
    (first, anchors): (usize, usize),
) -> bool {
    if first == 0 || first == anchors {
        return first > 0;
    }
    let before = line
        .fragments()
        .filter(|fragment| {
            matches!(fragment, shodo::Fragment::OutOfFlowAnchor(other)
                if crate::layout::page_pipeline::precedes_in_tree(doc, other.node.0 as usize, node))
        })
        .count();
    before < first
}

/// Whether some text of `line` reads against the line's direction.
fn reads_against(line: &shodo::Line) -> bool {
    let rtl = line.used_direction() == Direction::Rtl;
    line.fragments().any(|fragment| {
        matches!(fragment, shodo::Fragment::GlyphRun(run) if (run.bidi_level() % 2 == 1) != rtl)
    })
}

/// Whether `c` is one of the formatting characters of bidirectional text,
/// which take no room of their own.
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Whether `fragment` ends the run of anchors and inline boxes that go on
/// from the line before at the start of a line: anything but an anchor or an
/// inline box that started on an earlier line.
fn starts_content(fragment: &shodo::Fragment<'_>) -> bool {
    match fragment {
        shodo::Fragment::OutOfFlowAnchor(_) => false,
        shodo::Fragment::InlineBox(piece) => piece.has_start_edge,
        _ => true,
    }
}

/// Whether `fragment` is text or an atomic inline.
fn holds_content(fragment: &shodo::Fragment<'_>) -> bool {
    matches!(
        fragment,
        shodo::Fragment::GlyphRun(_) | shodo::Fragment::Atomic(_)
    )
}

/// Where the anchors of the positioned boxes of some lines put the boxes,
/// with the end of the content of each line found once.
///
/// Collapsible spaces at the end of a line are removed (CSS Text 3, 4.1.3),
/// and an anchor after them sits where the content ends. An anchor of an
/// inline-level box that the line breaker put at the start of a line, past
/// the spaces where the line before it broke, stays with that line, at its
/// end, when the spaces fit on it and no inline box around the anchor starts
/// on the later line: that is where Chromium puts it. A block-level box sits
/// below that line either way, so its anchor stays where it is.
///
/// Positions run from the line's start edge, the right one in a line that
/// reads right to left, where the spaces at the end of the line sit at its
/// left (UAX #9, rule L1). Preserved spaces that hang count as removed.
pub(super) struct AnchorPlaces<'a> {
    doc: &'a Document,
    lines: &'a [shodo::Line],
    ends: HashMap<usize, Option<LineEnd>>,
}

/// The end of the content of a line, from its start edge.
#[derive(Clone, Copy)]
struct LineEnd {
    /// Where the spaces that hang at the end of the line start.
    spaces: f32,
    /// The advance of those spaces.
    hang: f32,
    /// Where the content ends: the end of its text without those spaces, or
    /// of the box of an inline element or atomic inline that ends later.
    content: f32,
}

impl<'a> AnchorPlaces<'a> {
    pub(super) fn new(doc: &'a Document, lines: &'a [shodo::Line]) -> Self {
        Self {
            doc,
            lines,
            ends: HashMap::new(),
        }
    }

    /// The line and inline position where `anchor`, on line `index`, puts its
    /// box, with the bidi level parity of the anchor when the place sets it
    /// (see [`OofAnchor`]). `leading` tells that nothing but anchors and
    /// inline boxes that started on an earlier line come before it on its
    /// line, and `trailing` that no text or atomic inline comes after it.
    pub(super) fn place(
        &mut self,
        index: usize,
        leading: bool,
        trailing: bool,
        anchor: shodo::AnchorFragment,
    ) -> OofAnchor {
        // Positions are snapped to 1/64 px by the line engine.
        const SLACK: f32 = 1.0 / 32.0;
        let position = anchor.inline_position;
        let node = anchor.node.0 as usize;
        let inline_level = anchor.kind == shodo::node::OutOfFlowKind::Absolute
            && self.doc.has_inline_static_position(node);
        if !inline_level {
            return (index, position, None);
        }
        let before = index.checked_sub(1).filter(|&before| {
            let line = &self.lines[before];
            leading
                && line.break_reason() == shodo::BreakReason::Regular
                && line.remaining_inline_size() + SLACK >= hanging_spaces(line)
        });
        if let Some(before) = before
            && let Some(end) = self.end(before)
            && let Some(moved) = moved_to_line_end(&self.lines[before], &self.lines[index], end)
        {
            return (before, moved.0, moved.1);
        }
        // Only the spaces before the anchor are taken out: an end margin
        // after them stays, and has no fragment that would tell its end.
        match trailing.then(|| self.end(index)).flatten() {
            Some(end) => (
                index,
                position - (position - end.spaces).clamp(0.0, end.hang),
                None,
            ),
            None => (index, position, None),
        }
    }

    /// The end of the content of line `index`.
    fn end(&mut self, index: usize) -> Option<LineEnd> {
        let lines = self.lines;
        *self
            .ends
            .entry(index)
            .or_insert_with(|| content_end(&lines[index]))
    }
}

/// Where on `line` the anchor that leads the line `next` sits once moved to
/// the end of `line`, with its bidi level parity when that sets it.
///
/// In text of one direction the anchor sits where the content ends. Where
/// some text reads against the line's direction, the anchor takes the
/// direction of the text on both sides of it when they agree (UAX #9, rule
/// N1): against the line's direction it then sits at the start of the last
/// run, where that text ends, past the atomic inlines that go on from it.
/// Without text on either line the anchor stays where the line breaker put
/// it (`None`).
fn moved_to_line_end(
    line: &shodo::Line,
    next: &shodo::Line,
    end: LineEnd,
) -> Option<(f32, Option<bool>)> {
    if !reads_against(line) && !reads_against(next) {
        return Some((end.content, None));
    }
    let (last, first) = (last_text_run(line)?, first_text_run(next)?);
    let rtl = line.used_direction() == Direction::Rtl;
    let odd = last.bidi_level() % 2 == 1;
    let same = odd == (first.bidi_level() % 2 == 1);
    Some(if same && odd != rtl {
        // Positions are snapped to 1/64 px by the line engine.
        const SLACK: f32 = 1.0 / 32.0;
        let mut start = last.inline_start();
        while let Some(atomic) = line.fragments().find_map(|fragment| match fragment {
            shodo::Fragment::Atomic(atomic)
                if (atomic.margin_rect.inline_start + atomic.margin_rect.inline_size - start)
                    .abs()
                    < SLACK
                    && atomic.margin_rect.inline_size > 0.0 =>
            {
                Some(atomic.margin_rect.inline_start)
            }
            _ => None,
        }) {
            start = atomic;
        }
        (start, Some(odd))
    } else {
        (end.content, None)
    })
}

/// The line and inline position where an out-of-flow box is anchored, and,
/// when its place sets it, whether the anchor has an odd bidi level (see
/// [`anchor_has_odd_level`] for the others).
pub(crate) type OofAnchor = (usize, f32, Option<bool>);

/// The run of `line` that holds the last text in logical order, past the
/// white space at its end.
fn last_text_run<'l>(line: &'l shodo::Line) -> Option<shodo::GlyphRunView<'l>> {
    text_runs(line).max_by_key(|run| run.text_range().end)
}

/// The run of `line` that holds its first text in logical order.
fn first_text_run<'l>(line: &'l shodo::Line) -> Option<shodo::GlyphRunView<'l>> {
    text_runs(line).min_by_key(|run| run.text_range().start)
}

/// The runs of `line` that hold more than white space and the controls of
/// bidirectional embeddings and isolates.
fn text_runs<'l>(line: &'l shodo::Line) -> impl Iterator<Item = shodo::GlyphRunView<'l>> {
    let text = line.text();
    let blank = |c: char| c.is_whitespace() || is_bidi_control(c);
    line.fragments().filter_map(move |fragment| match fragment {
        shodo::Fragment::GlyphRun(run)
            if text
                .get(run.text_range())
                .is_some_and(|text| !text.chars().all(blank)) =>
        {
            Some(run)
        }
        _ => None,
    })
}

/// The advance of the spaces that hang at the end of `line`, without the
/// punctuation that hangs there.
fn hanging_spaces(line: &shodo::Line) -> f32 {
    line.hang_end().min(line.trailing_whitespace())
}

/// Where the content of `line` ends, before the spaces that hang at its end,
/// and where those spaces start, from the line's start edge. The spaces at
/// the end of a line take its direction (UAX #9, rule L1), so they come last
/// whatever the text reads. The runs of text hold those spaces; the boxes of
/// inline elements leave them out. A tab has no glyph to tell where it ends, so a line whose
/// trailing white space holds one is left as it is.
fn content_end(line: &shodo::Line) -> Option<LineEnd> {
    let trailing_tab = line
        .text()
        .get(line.text_range())
        .unwrap_or_default()
        .chars()
        .rev()
        .take_while(|&c| c.is_whitespace() || c == '\u{FFFC}')
        .any(|c| c == '\t');
    let mut text = None::<f32>;
    let mut boxes = None::<f32>;
    for fragment in line.fragments() {
        match fragment {
            shodo::Fragment::GlyphRun(run) => {
                let end = run.inline_start() + run.inline_size();
                text = Some(text.map_or(end, |text| text.max(end)));
            }
            shodo::Fragment::Atomic(atomic) => {
                let end = atomic.margin_rect.inline_start + atomic.margin_rect.inline_size;
                boxes = Some(boxes.map_or(end, |boxes| boxes.max(end)));
            }
            shodo::Fragment::InlineBox(piece) => {
                let end = piece.rect.inline_start + piece.rect.inline_size;
                boxes = Some(boxes.map_or(end, |boxes| boxes.max(end)));
            }
            _ => {}
        }
    }
    let hang = hanging_spaces(line);
    let text = text.map(|end| end - hang);
    // The fragments leave out end margins, but the line's content takes
    // them: it ends its width after where it starts, unless an inline box
    // with a margin of its own starts it.
    let start = line
        .fragments()
        .find(|fragment| !matches!(fragment, shodo::Fragment::OutOfFlowAnchor(_)))
        .and_then(|fragment| match fragment {
            shodo::Fragment::GlyphRun(run) => Some(run.inline_start()),
            shodo::Fragment::Atomic(atomic) => Some(atomic.margin_rect.inline_start),
            shodo::Fragment::InlineBox(piece) if !piece.has_start_edge => {
                Some(piece.rect.inline_start)
            }
            _ => None,
        });
    let flow = start.map(|start| start + line.inline_size() + line.hang_end() - hang);
    let content = [text, boxes, flow].into_iter().flatten().reduce(f32::max);
    content
        .map(|content| LineEnd {
            spaces: text.unwrap_or(f32::INFINITY),
            hang,
            content,
        })
        .filter(|_| !trailing_tab)
}

/// How far the columns moved the line `line`: the range of `fragments` that
/// holds it starts its first line at the top of its column, at the column's
/// inline offset (see [`move_atomics_to_columns`]).
fn column_shift(
    lines: &IfcLines,
    fragments: &[crate::node::MulticolTextFragment],
    line: usize,
) -> (f32, f32) {
    fragments
        .iter()
        .find(|fragment| (fragment.line_start..fragment.line_end).contains(&line))
        .and_then(|fragment| {
            let first = lines.lines.get(fragment.line_start)?;
            Some((fragment.x, fragment.y - first.block_offset()))
        })
        .unwrap_or((0.0, 0.0))
}

/// `position` moved by `dx` and `dy`.
fn shifted_static_position(
    mut position: Point<AxisStaticPosition>,
    dx: f32,
    dy: f32,
) -> Point<AxisStaticPosition> {
    position.x.area.start += dx;
    position.x.area.end += dx;
    position.y.area.start += dy;
    position.y.area.end += dy;
    position
}

/// Where the static position of the out-of-flow box `node` lies along the
/// block axis of the paragraph, from the content box's block-start edge.
///
/// A box that was inline-level starts at the top of the line of its anchor. A
/// block-level one sits where an in-flow block would be there: below the line
/// when text or an atomic inline comes before it on the line, and at the top
/// of the line otherwise (CSS 2.1 10.6.4). One without an anchor has no line
/// of its own: it follows the lines that come after the block child before it
/// and before the next block child or block-level `::after` (or that block
/// itself when no line does), or, when no block child comes before it, at
/// the start of the first block child or block-level `::after` (see
/// [`leading_static_offset`]). `boxes` are the paragraph's boxes in document
/// order.
///
/// Also gives, for a box without an anchor, the index of the line it follows
/// (see [`leading_static_offset`]), or `None` when no line of its own comes
/// before it.
fn static_block_offset(
    lines: &IfcLines,
    boxes: &[(usize, IfcBoxKind)],
    node: usize,
    anchor: Option<(usize, f32)>,
    inline_level: bool,
) -> (f32, Option<usize>) {
    if let Some((index, position)) = anchor {
        let top = lines.line_top(index);
        let line = &lines.lines[index];
        let offset = if inline_level || !content_precedes_anchor(line, position) {
            top
        } else {
            top + line.block_size()
        };
        return (offset, None);
    }
    let mut block_before = None;
    let mut block_after = None;
    let mut reached = false;
    for &(id, kind) in boxes {
        #[cfg(test)]
        tests::OOF_BOX_VISITS.with(|count| count.set(count.get() + 1));
        if id == node {
            reached = true;
        } else if kind == IfcBoxKind::Block {
            if reached {
                block_after = Some(id);
                break;
            }
            block_before = Some(id);
        }
    }
    match block_before {
        // A fragmenting layout records no block ends: take the end of the
        // content.
        Some(block) => lines
            .block_ends
            .iter()
            .inspect(|_| {
                #[cfg(test)]
                tests::OOF_METADATA_VISITS.with(|count| count.set(count.get() + 1));
            })
            .find(|&&(id, ..)| id == block)
            .map_or(
                (
                    lines.height + lines.shifts.aligned(),
                    lines.lines.len().checked_sub(1),
                ),
                |&(_, next_line, end)| {
                    // A line holding nothing but the box is dropped, so the box
                    // has no anchor and the lines after the block are all before
                    // it: it follows the last of them, up to the next block or the
                    // `::after` block, whose lines come after the box.
                    let next_block = block_after
                        .and_then(|id| {
                            lines
                                .block_line_starts
                                .iter()
                                .inspect(|_| {
                                    #[cfg(test)]
                                    tests::OOF_METADATA_VISITS
                                        .with(|count| count.set(count.get() + 1));
                                })
                                .find(|&&(b, _)| b == id)
                        })
                        .map(|&(_, first)| first);
                    let blocks_before = lines
                        .block_line_starts
                        .iter()
                        .inspect(|_| {
                            #[cfg(test)]
                            tests::OOF_METADATA_VISITS.with(|count| count.set(count.get() + 1));
                        })
                        .position(|&(id, _)| id == block)
                        .map_or(0, |index| index + 1);
                    let generated_block = lines
                        .generated_block_starts
                        .iter()
                        .inspect(|_| {
                            #[cfg(test)]
                            tests::OOF_METADATA_VISITS.with(|count| count.set(count.get() + 1));
                        })
                        .find(|&&(count, _)| count >= blocks_before)
                        .map(|&(_, first)| first);
                    let lines_end = next_block
                        .into_iter()
                        .chain(generated_block)
                        .min()
                        .unwrap_or(lines.lines.len());
                    match lines_end.checked_sub(1).filter(|&last| last >= next_line) {
                        Some(last) => (
                            lines.line_top(last) + lines.lines[last].block_size(),
                            Some(last),
                        ),
                        None => (end + lines.shift_of(next_line), None),
                    }
                },
            ),
        None => leading_static_offset(lines),
    }
}

/// The static block offset of an out-of-flow box without an anchor that no
/// block child comes before: only a `::before` and its lines can. The box
/// sits where the first block child or block-level `::after` after it starts,
/// below the margins above that block but not its own, as an empty in-flow
/// block there would (CSS 2.1 10.6.4). With neither after it, it follows all
/// the content, or starts the paragraph when there is none.
///
/// Also gives the line the box follows: the last line before that block, or
/// the last line when none comes after it.
fn leading_static_offset(lines: &IfcLines) -> (f32, Option<usize>) {
    match lines.first_block_start {
        // The box moves with the content before it, and not with the block
        // after it when pagination moves that block alone.
        Some((next_line, start)) => {
            let last = next_line.checked_sub(1);
            (
                start + last.map_or(lines.shifts.aligned(), |last| lines.shift_of(last)),
                last,
            )
        }
        None if lines.lines.is_empty() && lines.placed_blocks.is_empty() => {
            (lines.shifts.aligned(), None)
        }
        None => (
            lines.height + lines.shifts.aligned(),
            lines.lines.len().checked_sub(1),
        ),
    }
}

/// The static position of an out-of-flow box in a paragraph of a vertical
/// writing mode, on physical axes. Its block-start edge lies `block_offset`
/// from the block-start edge of the content box, which is the right edge in
/// `vertical-rl` and the left edge in `vertical-lr`.
///
/// A box that was inline-level lies at its anchor, `anchor.0` from the
/// inline-start edge of the content box, and extends the way the text around
/// it reads: downwards for left-to-right text and upwards for right-to-left
/// text (`anchor.1`), but the other way round in `sideways-lr`, which lays
/// the lines out upwards. One without an anchor that sits on a line of its
/// own lies at `own_line.0` from the line-left edge of that line, the top
/// edge, or the bottom one in `sideways-lr`, with its edge `own_line.1` there.
/// Any other box starts on the inline-start edge of the content box. The
/// inline direction is reversed, so that its start is the bottom edge, by
/// `direction: rtl` or by `sideways-lr`.
fn vertical_static_position(
    writing_mode: WritingMode,
    rtl: bool,
    anchor: Option<(f32, bool)>,
    own_line: Option<(f32, AxisStaticEdge)>,
    block_offset: f32,
    (content_left, content_top): (f32, f32),
    (content_right, inline_extent): (f32, f32),
) -> Point<AxisStaticPosition> {
    let x = if matches!(
        writing_mode,
        WritingMode::VerticalRl | WritingMode::SidewaysRl
    ) {
        AxisStaticPosition::from_edge(content_right - block_offset, AxisStaticEdge::End)
    } else {
        AxisStaticPosition::from_edge(content_left + block_offset, AxisStaticEdge::Start)
    };
    let reversed = rtl != (writing_mode == WritingMode::SidewaysLr);
    let y = match anchor {
        Some((offset, odd_level)) => {
            let at = if reversed {
                content_top + inline_extent - offset
            } else {
                content_top + offset
            };
            let reads_upwards = odd_level != (writing_mode == WritingMode::SidewaysLr);
            AxisStaticPosition::from_edge(
                at,
                if reads_upwards {
                    AxisStaticEdge::End
                } else {
                    AxisStaticEdge::Start
                },
            )
        }
        // A line of its own is measured from its line-left edge: the top,
        // or the bottom in `sideways-lr` (CSS Writing Modes 4 §6.4).
        None => match own_line {
            Some((at, edge)) if writing_mode == WritingMode::SidewaysLr => {
                // The line gives the box its start or its end edge, never
                // its center.
                let flipped = if edge == AxisStaticEdge::End {
                    AxisStaticEdge::Start
                } else {
                    AxisStaticEdge::End
                };
                AxisStaticPosition::from_edge(content_top + inline_extent - at, flipped)
            }
            Some((at, edge)) => AxisStaticPosition::from_edge(content_top + at, edge),
            None if reversed => {
                AxisStaticPosition::from_edge(content_top + inline_extent, AxisStaticEdge::End)
            }
            None => AxisStaticPosition::from_edge(content_top, AxisStaticEdge::Start),
        },
    };
    Point { x, y }
}

/// Whether the out-of-flow box `node` of the paragraph rooted at `idx` sits
/// in an inline box of the paragraph (an inline element or a ruby box).
fn has_inline_ancestor(tree: &Document, idx: usize, owner: usize, node: usize) -> bool {
    tree.ancestors(node)
        .take_while(|&id| id != idx && id != owner)
        .any(|id| tree.nodes[id].display().is_inline_level())
}

/// The inline-level out-of-flow children of the paragraph rooted at `idx`
/// that Chromium keeps out of the lines after them, each with the block
/// offset where it sits, from the content box's block-start edge: a box that
/// follows a block child, with nothing but floats between, and comes before
/// a float child, with no line content between.
///
/// Inline content after a block child goes into an anonymous block box (CSS
/// 2.1, 9.2.1.1), which Chromium builds as it meets the content: the
/// out-of-flow boxes right before the content join that box, but a float in
/// between leaves the ones before it as children of the root. Such a box
/// takes the static position of a block-level box there: below the block,
/// before the floats move the lines down, on a line that holds nothing, so
/// neither the float after it nor the text of the line beside the float
/// moves it.
///
/// A layout that records no block ends (a fragmenting one) leaves every box
/// at its anchor.
fn boxes_before_floats_after_a_block(
    tree: &LayoutSession<'_>,
    idx: usize,
    lines: &IfcLines,
) -> HashMap<usize, f32> {
    let mut found = HashMap::new();
    let root = tree.nodes[idx].ifc.as_ref().expect("the paragraph's root");
    // The root's block-level `::before` comes before every child.
    let root_before = generated_block_end(root, lines, idx, PseudoElem::Before);
    let has = |kind| root.boxes.iter().any(|b| b.kind == kind);
    if !has(IfcBoxKind::Float) || (!has(IfcBoxKind::Block) && root.generated_blocks.is_empty()) {
        return found;
    }
    let cascade = tree.style_views.cascade();
    // The block the children since it follow, while no line content has come
    // since. Where it ends is looked up once a float needs it.
    let mut after_block = root_before.map(|end| PrecedingBlock::Ended(Some(end)));
    // The block ends of the lines by block, indexed when first needed.
    let mut ends: Option<HashMap<usize, f32>> = None;
    // The out-of-flow boxes after the last block or float, with no line
    // content between.
    let mut waiting = Vec::new();
    for child in paragraph_children(tree, cascade, idx) {
        let id = match child {
            ParagraphChild::Content => {
                after_block = None;
                waiting.clear();
                continue;
            }
            ParagraphChild::Block(element, pseudo) => {
                after_block = Some(PrecedingBlock::Generated(element, pseudo));
                waiting.clear();
                continue;
            }
            ParagraphChild::Node(id) => id,
        };
        let child = &tree.nodes[id];
        let kind = match child.kind() {
            NodeKind::Element => super::projection::box_kind(cascade, tree, id),
            _ => None,
        };
        match child.kind() {
            // White space that makes no line is no line content.
            NodeKind::Text if !super::assign::text_makes_a_line(tree, cascade, id) => {}
            NodeKind::Element if kind == Some(IfcBoxKind::OutOfFlow) => waiting
                .extend((after_block.is_some() && child.display().is_inline_level()).then_some(id)),
            NodeKind::Element
                if child.display() == DisplayValue::None || child.is_unrendered_html_element() => {}
            NodeKind::Element if kind == Some(IfcBoxKind::Float) => {
                if !waiting.is_empty()
                    && let Some(block) = &mut after_block
                {
                    let end = block.end(
                        |id| {
                            ends.get_or_insert_with(|| {
                                lines
                                    .block_ends
                                    .iter()
                                    .map(|&(id, next_line, end)| {
                                        (id, end + lines.shift_of(next_line))
                                    })
                                    .collect()
                            })
                            .get(&id)
                            .copied()
                        },
                        |element, pseudo| generated_block_end(root, lines, element, pseudo),
                    );
                    found.extend(
                        end.into_iter()
                            .flat_map(|end| waiting.iter().map(move |&node| (node, end))),
                    );
                }
                waiting.clear();
            }
            NodeKind::Element if kind == Some(IfcBoxKind::Block) => {
                // The parts of an anonymous table are one block child.
                let block = tree.anonymous_table_of(id).unwrap_or(id);
                after_block = Some(PrecedingBlock::Child(block));
                waiting.clear();
            }
            NodeKind::Text | NodeKind::Element => {
                after_block = None;
                waiting.clear();
            }
            _ => {}
        }
    }
    found
}

/// The block that the children of a paragraph since it follow (see
/// [`boxes_before_floats_after_a_block`]).
enum PrecedingBlock {
    /// A block child.
    Child(usize),
    /// The block-level `pseudo` of a `display: contents` element.
    Generated(usize, PseudoElem),
    /// A block whose end was looked up: the block offset where the content
    /// after it starts, `None` when the lines do not record it.
    Ended(Option<f32>),
}

impl PrecedingBlock {
    /// Where the content after the block starts: looked up the first time,
    /// with `child_end` for a block child and `generated_end` for a generated
    /// block, and kept.
    fn end(
        &mut self,
        child_end: impl FnOnce(usize) -> Option<f32>,
        generated_end: impl FnOnce(usize, PseudoElem) -> Option<f32>,
    ) -> Option<f32> {
        let end = match *self {
            Self::Child(id) => child_end(id),
            Self::Generated(element, pseudo) => generated_end(element, pseudo),
            Self::Ended(end) => end,
        };
        *self = Self::Ended(end);
        end
    }
}

/// The block offset where the content after the block-level `pseudo` of
/// `element` starts in the paragraph `root` with `lines`: below its border
/// box and its block-end margin, moved as its last line was. `None` when it
/// is not a block laid out in the paragraph.
fn generated_block_end(
    root: &IfcRoot,
    lines: &IfcLines,
    element: usize,
    pseudo: PseudoElem,
) -> Option<f32> {
    let id = crate::generated_content::generated_node_id(element, pseudo) as u64;
    let block = root
        .generated_blocks
        .iter()
        .find(|block| block.start == id)?;
    let placed = lines
        .placed_blocks
        .iter()
        .find(|placed| placed.node == id)?;
    Some(
        placed.border_box.y
            + placed.border_box.height
            + block.margins(lines.width).bottom
            + lines.shift_of(placed.end_line),
    )
}

/// A child of a paragraph's root, in document order, with the children of a
/// `display: contents` element in its place (CSS Display 3, 2.5).
enum ParagraphChild {
    Node(usize),
    /// The inline `::before` or `::after` of a `display: contents` element:
    /// line content.
    Content,
    /// The block-level `::before` or `::after` of a `display: contents`
    /// element.
    Block(usize, PseudoElem),
}

/// The children of the paragraph rooted at `idx`, in document order, each
/// a node or the `::before` or `::after` of an element. An anonymous table
/// cell lists the children of its owner that it wraps, and the owner's
/// `::before` or `::after` where the cell holds it.
fn paragraph_top_level(
    tree: &Document,
    idx: usize,
) -> Box<dyn Iterator<Item = (usize, Option<PseudoElem>)> + '_> {
    match tree.anonymous_cell_content(idx) {
        Some(content) => Box::new(content),
        None => Box::new(tree.nodes[idx].children.iter().map(|&id| (id, None))),
    }
}

/// The children of the paragraph rooted at `idx` (see [`ParagraphChild`]).
fn paragraph_children(
    tree: &Document,
    cascade: &raikiri_style::CascadeResult,
    idx: usize,
) -> Vec<ParagraphChild> {
    enum Step {
        Enter(usize),
        Generated(usize, PseudoElem),
    }
    let generated = |element, pseudo| {
        crate::generated_content::is_in_flow_generated_text(cascade, element, pseudo).then(|| {
            let inline = cascade
                .pseudo
                .get(&(raikiri_style::StyleNodeId::new(element as u64), pseudo))
                .is_some_and(|cv| cv.display.is_inline_level());
            if inline {
                ParagraphChild::Content
            } else {
                ParagraphChild::Block(element, pseudo)
            }
        })
    };
    let mut children = Vec::new();
    let mut stack: Vec<Step> = paragraph_top_level(tree, idx)
        .map(|(id, pseudo)| pseudo.map_or(Step::Enter(id), |pseudo| Step::Generated(id, pseudo)))
        .collect();
    stack.reverse();
    while let Some(step) = stack.pop() {
        match step {
            Step::Generated(element, pseudo) => children.extend(generated(element, pseudo)),
            Step::Enter(id)
                if tree.nodes[id].kind() == NodeKind::Element
                    && tree.nodes[id].display() == DisplayValue::Contents
                    && !tree.nodes[id].is_unrendered_html_element() =>
            {
                stack.push(Step::Generated(id, PseudoElem::After));
                stack.extend(
                    tree.nodes[id]
                        .children
                        .iter()
                        .rev()
                        .map(|&child| Step::Enter(child)),
                );
                stack.push(Step::Generated(id, PseudoElem::Before));
            }
            Step::Enter(id) => children.push(ParagraphChild::Node(id)),
        }
    }
    children
}

/// Mark the out-of-flow boxes of the paragraph rooted at `idx` (or at
/// `owner`, the source owner of an anonymous cell's content) that come after
/// a block-level `::before` or `::after` of an element in it, in document
/// order: a `::before` comes before its element's content, an `::after`
/// after it.
fn mark_generated_blocks_before(
    tree: &Document,
    root: &IfcRoot,
    (idx, owner): (usize, usize),
    surroundings: &mut HashMap<usize, BoxSurroundings>,
) {
    let (befores, afters) = generated_block_origins(root);
    if befores.is_empty() && afters.is_empty() {
        return;
    }
    let mut seen = false;
    // The elements whose `::after` is still to come: their content goes on.
    let mut open: Vec<usize> = Vec::new();
    let mut left = surroundings.len();
    // An anonymous cell has no children in the document; its content is
    // its owner's.
    for node in tree.preorder(if owner == idx { idx } else { owner }) {
        while let Some(&element) = open.last()
            && !tree.ancestors(node).any(|id| id == element)
        {
            open.pop();
            seen = true;
        }
        if let Some(around) = surroundings.get_mut(&node) {
            around.block_before |= seen;
            left -= 1;
        }
        if left == 0 {
            break;
        }
        seen |= befores.contains(&node);
        if afters.contains(&node) {
            open.push(node);
        }
    }
}

/// The out-of-flow boxes among the children of the paragraph rooted at `idx`
/// that Chromium puts in the anonymous block holding the line content of
/// their run of children between two block-level ones: an inline element,
/// even an empty one or one that holds a block, or text that makes a line.
///
/// Chromium starts that block at the first such content of the run, and the
/// out-of-flow boxes right before the content join it, unless a float comes
/// between them (see [`boxes_before_floats_after_a_block`]). A box in the
/// block that has no anchor sits on a line like the others there; a box out
/// of it sits on a line that holds nothing at all. An anonymous cell holds
/// the children of its owner that it wraps.
fn boxes_in_anonymous_line_blocks(tree: &LayoutSession<'_>, idx: usize) -> HashSet<usize> {
    let mut found = HashSet::new();
    let cascade = tree.style_views.cascade();
    // The run's anonymous block has started.
    let mut started = false;
    // The boxes of the run before it starts, since the last float.
    let mut waiting = Vec::new();
    for child in paragraph_children(tree, cascade, idx) {
        let content = match child {
            ParagraphChild::Content => true,
            ParagraphChild::Block(..) => {
                started = false;
                waiting.clear();
                continue;
            }
            ParagraphChild::Node(id) => {
                let node = &tree.nodes[id];
                match node.kind() {
                    NodeKind::Text => super::assign::text_makes_a_line(tree, cascade, id),
                    NodeKind::Element
                        if node.display() != DisplayValue::None
                            && !node.is_unrendered_html_element() =>
                    {
                        match super::projection::box_kind(cascade, tree, id) {
                            Some(IfcBoxKind::OutOfFlow) if started => {
                                found.insert(id);
                                false
                            }
                            Some(IfcBoxKind::OutOfFlow) => {
                                waiting.push(id);
                                false
                            }
                            Some(IfcBoxKind::Block) => {
                                started = false;
                                waiting.clear();
                                false
                            }
                            Some(IfcBoxKind::Float) => {
                                waiting.clear();
                                false
                            }
                            _ => true,
                        }
                    }
                    _ => false,
                }
            }
        };
        if content {
            started = true;
            found.extend(waiting.drain(..));
        }
    }
    found
}

/// The elements of the paragraph of `root` whose `::before` and whose
/// `::after` are block-level boxes laid out in it.
fn generated_block_origins(root: &IfcRoot) -> (HashSet<usize>, HashSet<usize>) {
    let mut befores = HashSet::new();
    let mut afters = HashSet::new();
    let origins = root
        .generated_blocks
        .iter()
        .filter(|block| block.of_root.is_none())
        .filter_map(|block| crate::generated_content::generated_origin(block.start as usize));
    for (element, pseudo) in origins {
        if pseudo == raikiri_style::PseudoElem::Before {
            befores.insert(element);
        } else if pseudo == raikiri_style::PseudoElem::After {
            afters.insert(element);
        }
    }
    (befores, afters)
}

/// The static block offsets of the out-of-flow boxes of the paragraph rooted
/// at `idx`, for the boxes without an anchor, with the line each box follows
/// (see [`static_block_offset`]). Empty for a fragmenting layout, which
/// records no block starts.
///
/// Such a box sits where an empty block would: at the start of the first
/// block-level box after it in document order, a block child or a block-level
/// `::before` or `::after` of an element, which can sit anywhere among the
/// content, below the margins above that box but not its own (CSS 2.1
/// 10.6.4), or at the end of the content when none comes after it. It
/// follows the last line before that box, unless a block-level box comes
/// between them.
fn offsets_in_document_order(
    tree: &Document,
    lines: &IfcLines,
    idx: usize,
) -> HashMap<usize, (f32, Option<usize>)> {
    enum Step {
        Enter(usize),
        /// The element's `::after` block comes here.
        After,
        /// The `::before` of the element whose content an anonymous cell
        /// wraps comes here, a block-level box if it is one of the
        /// paragraph's.
        Before(usize),
    }
    if lines.block_starts.is_empty() {
        return HashMap::new();
    }
    #[cfg(test)]
    tests::OOF_ORDER_INDEX_BUILDS.with(|count| count.set(count.get() + 1));
    let root = tree.nodes[idx].ifc.as_ref().expect("the paragraph's root");
    let (befores, afters) = generated_block_origins(root);
    let mut kinds = HashMap::new();
    for b in &root.boxes {
        kinds.entry(b.node).or_insert(b.kind);
    }
    let mut left = root
        .boxes
        .iter()
        .filter(|b| b.kind == IfcBoxKind::OutOfFlow)
        .count();
    // The number of block-level boxes before each box, in document order.
    let mut counts = HashMap::new();
    let mut before = 0;
    // The `::after` of the element whose content an anonymous cell wraps
    // comes after every box in the cell, so it moves none of them.
    let mut stack: Vec<Step> = paragraph_top_level(tree, idx)
        .filter_map(|(id, pseudo)| match pseudo {
            None => Some(Step::Enter(id)),
            Some(PseudoElem::Before) => Some(Step::Before(id)),
            Some(_) => None,
        })
        .collect();
    stack.reverse();
    while let Some(step) = stack.pop() {
        #[cfg(test)]
        tests::OOF_BOX_VISITS.with(|count| count.set(count.get() + 1));
        let id = match step {
            Step::After => {
                before += 1;
                continue;
            }
            Step::Before(id) => {
                before += usize::from(befores.contains(&id));
                continue;
            }
            Step::Enter(id) => id,
        };
        // The parts of an anonymous table are one block child, which the
        // first stands for, unless the table is an atomic in the line.
        if let Some(table) = tree.anonymous_table_of(id) {
            before += usize::from(
                kinds.get(&table) != Some(&IfcBoxKind::Atomic)
                    && tree.anonymous_table_parts(table).and_then(<[usize]>::first) == Some(&id),
            );
            continue;
        }
        match kinds.get(&id) {
            Some(IfcBoxKind::OutOfFlow) => {
                if counts.insert(id, before).is_none() {
                    left -= 1;
                }
                if left == 0 {
                    break;
                }
                continue;
            }
            Some(IfcBoxKind::Block) => {
                before += 1;
                continue;
            }
            // Their content is laid out apart from the paragraph.
            Some(IfcBoxKind::Float | IfcBoxKind::Atomic) => continue,
            None => {}
        }
        before += usize::from(befores.contains(&id));
        if afters.contains(&id) {
            stack.push(Step::After);
        }
        stack.extend(
            tree.nodes[id]
                .children
                .iter()
                .rev()
                .map(|&child| Step::Enter(child)),
        );
    }
    counts
        .into_iter()
        .map(|(node, before)| {
            let (next_line, start) = lines
                .block_starts
                .get(before)
                .map_or((lines.lines.len(), lines.flow_end), |&(first, _, start)| {
                    (first, start)
                });
            // The lines of a generated block before the box are its own.
            let after_line = before
                .checked_sub(1)
                .and_then(|previous| lines.block_starts.get(previous))
                .map_or(0, |&(_, after, _)| after);
            let last = next_line.checked_sub(1).filter(|&last| last >= after_line);
            // The box moves with the content before it, and not with the
            // block after it when pagination moves that block alone.
            let shift = match last {
                Some(last) => lines.shift_of(last),
                None if before == 0 => lines.shifts.aligned(),
                None => lines.shift_of(after_line),
            };
            (node, (start + shift, last))
        })
        .collect()
}

/// Where the boxes of a paragraph stand around one of its out-of-flow boxes.
#[derive(Clone, Copy, Default)]
struct BoxSurroundings {
    /// A block-level box comes before it: a block child, or a block-level
    /// `::before` or `::after`, even one that holds no line.
    block_before: bool,
    /// The forward pass reached it, so a later listing of the same node
    /// keeps what surrounds the first.
    reached: bool,
    /// The first float or block-level box after it (see
    /// [`FloatSnapshots`]).
    boundary: Option<usize>,
}

/// The lines, missing from the lines of a paragraph, that its inline-level
/// out-of-flow boxes without an anchor sit on. They are measured along the
/// line from its line-left edge, in every writing mode.
struct HypotheticalLines<'a> {
    lines: &'a IfcLines,
    options: LineOptions,
    indent: raikiri_style::ComputedTextIndent,
    rtl: bool,
    surroundings: HashMap<usize, BoxSurroundings>,
}

impl<'a> HypotheticalLines<'a> {
    fn new(lines: &'a IfcLines, tree: &Document, (idx, owner): (usize, usize)) -> Self {
        let root = tree.nodes[idx].ifc.as_ref().expect("the paragraph's root");
        let mut surroundings = HashMap::new();
        let mut boundary = None;
        for b in root.boxes.iter().rev() {
            match b.kind {
                IfcBoxKind::Float | IfcBoxKind::Block => boundary = Some(b.node),
                IfcBoxKind::OutOfFlow => {
                    surroundings.insert(
                        b.node,
                        BoxSurroundings {
                            block_before: false,
                            reached: false,
                            boundary,
                        },
                    );
                }
                _ => {}
            }
        }
        // A node listed twice keeps what surrounds its first box, as the
        // reverse pass did. The root's block-level `::before` comes before
        // every box.
        let mut block_before = root
            .generated_blocks
            .iter()
            .any(|block| block.of_root == Some(raikiri_style::PseudoElem::Before));
        for b in &root.boxes {
            match b.kind {
                IfcBoxKind::Block => block_before = true,
                IfcBoxKind::OutOfFlow => {
                    if let Some(around) = surroundings.get_mut(&b.node)
                        && !around.reached
                    {
                        around.reached = true;
                        around.block_before = block_before;
                    }
                }
                _ => {}
            }
        }
        mark_generated_blocks_before(tree, root, (idx, owner), &mut surroundings);
        Self {
            lines,
            options: root.options,
            indent: root.indent,
            rtl: root.rtl,
            surroundings,
        }
    }

    /// Where the static position of the box `node` lies along its line,
    /// `block_offset` from the content box's block-start edge and after the
    /// line `preceding` (see [`static_block_offset`]): from the line-left edge
    /// of the content box, the left one in a horizontal paragraph, with the
    /// edge of the box that goes there.
    ///
    /// Chromium lays out two kinds of such a line. When the box follows a
    /// forced line break, or sits in an inline box, the line holds something
    /// and is a line like the others: it is narrowed by the indent of a first
    /// line (CSS Text 3, 8.1) and aligned as the last line before the block or
    /// the end that follows it (6.3). Otherwise the line holds nothing at all:
    /// it is aligned by `text-align` alone (see
    /// [`block_flow::static_inline_share`]) and the indent moves its aligned
    /// point (see [`block_flow::static_line_indent`]). Either line is set in
    /// by the floats placed before the box's boundary.
    fn anchor(
        &self,
        node: usize,
        in_inline_box: bool,
        block_offset: f32,
        preceding: Option<usize>,
    ) -> (f32, AxisStaticEdge) {
        let lines = self.lines;
        let around = self.surroundings.get(&node).copied().unwrap_or_default();
        // The floats are where the lines were laid out, before `align-content`
        // moved them.
        let unaligned = block_offset - lines.shifts.aligned();
        let space = lines.line_floats.as_ref().map_or(
            LineSpace {
                inline_start: 0.0,
                inline_size: lines.width,
            },
            |floats| floats.space_at(unaligned, around.boundary),
        );
        // The box follows a forced break when the line before it ends with
        // one. The lines of a block-level `::before` or `::after` belong to
        // that block, which ends before the box.
        let after_break = preceding.is_some_and(|index| {
            // The blocks' lines are listed in order and do not overlap.
            let blocks = &lines.generated_block_lines;
            let at = blocks.partition_point(|&(_, end)| end <= index);
            lines.lines[index].forced_break().is_some()
                && blocks.get(at).is_none_or(|&(start, _)| start > index)
        });
        let text_indent = self.options.text_indent;
        let (start, end, share, shift) = if in_inline_box || after_break {
            let first = !around.block_before && preceding.is_none();
            let indented = (first || (text_indent.each_line && after_break)) != text_indent.hanging;
            let indent = if indented {
                resolve_indent(self.indent, lines.width)
            } else {
                0.0
            };
            let (start, end) = if self.rtl {
                (
                    space.inline_start,
                    space.inline_start + space.inline_size - indent,
                )
            } else {
                (
                    space.inline_start + indent,
                    space.inline_start + space.inline_size,
                )
            };
            (start, end, self.share(true), 0.0)
        } else {
            let shift =
                block_flow::static_line_indent(self.indent, text_indent.hanging, lines.width);
            (
                space.inline_start,
                space.inline_start + space.inline_size,
                self.share(false),
                if self.rtl { -shift } else { shift },
            )
        };
        // A float wider than the line leaves no room; the point then stays
        // at the line's start edge.
        let room = (end - start).max(0.0);
        if self.rtl {
            (end - room * (1.0 - share) + shift, AxisStaticEdge::End)
        } else {
            (start + room * share + shift, AxisStaticEdge::Start)
        }
    }

    /// The share of the line's free room before the box, from the left edge
    /// (0) to the right edge (1): `text-align-last` aligns a `last` line.
    /// With nothing to justify on the line, `justify` keeps the start edge.
    fn share(&self, last: bool) -> f32 {
        use shodo::style::{TextAlign, TextAlignLast};
        let start = if self.rtl { 1.0 } else { 0.0 };
        let last_share = match self.options.text_align_last {
            _ if !last => None,
            TextAlignLast::Auto => None,
            TextAlignLast::Start | TextAlignLast::Justify => Some(start),
            TextAlignLast::End => Some(1.0 - start),
            TextAlignLast::Left => Some(0.0),
            TextAlignLast::Right => Some(1.0),
            TextAlignLast::Center => Some(0.5),
        };
        last_share.unwrap_or(match self.options.text_align {
            TextAlign::Left => 0.0,
            TextAlign::Right => 1.0,
            TextAlign::Center => 0.5,
            TextAlign::End => 1.0 - start,
            TextAlign::Start
            | TextAlign::Justify
            | TextAlign::JustifyAll
            | TextAlign::MatchParent => start,
        })
    }
}

/// The start of a box of `size` along an axis whose static position is `axis`,
/// with its margins inside the position.
fn start_of(axis: AxisStaticPosition, size: f32, margin_start: f32, margin_end: f32) -> f32 {
    match axis.align.keyword {
        AxisStaticEdge::End => axis.area.end - margin_end - size,
        _ => axis.area.start + margin_start,
    }
}

/// A padding box in the coordinates of the root's border box.
#[derive(Clone, Copy)]
struct PaddingBox {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// Place the absolutely positioned and fixed boxes of the paragraph rooted at
/// `idx`, once its lines are final and its border box is `border_box`, the
/// way taffy's block algorithm places the positioned children of a block
/// (CSS 2.1 10.3.7, 10.6.4): against the root's padding box, an `auto` inset
/// pair taking the static position. That position is where the box's anchor
/// sits in the lines: at the anchor for a box that was inline-level, and for
/// one that was block-level where a block would be there (see
/// [`static_block_offset`]). The axes of a vertical root are laid on the
/// physical ones by [`vertical_static_position`].
///
/// An absolutely positioned box inside a positioned inline element is placed
/// against that element instead: the bounding box of the padding boxes of its
/// pieces on the lines, moved by its offset (CSS 2.1 10.1). An inline element
/// that is a containing block through `filter` or `will-change` is one for
/// fixed boxes as well.
pub(crate) fn place_out_of_flow(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    border_box: Size<f32>,
    output: &mut LayoutOutput,
) {
    let Some(root) = tree.nodes[idx].ifc.as_ref() else {
        return;
    };
    let positioned: Vec<usize> = root
        .boxes
        .iter()
        .filter(|b| b.kind == IfcBoxKind::OutOfFlow)
        .map(|b| b.node)
        .collect();
    if positioned.is_empty() && output.oof_candidates.is_empty() {
        return;
    }
    let rtl = root.rtl;
    let writing_mode = root.writing_mode;
    let vertical_root = writing_mode != WritingMode::HorizontalTb;
    let Some(lines) = root.lines.clone() else {
        return;
    };
    // The columns that the lines of a horizontal root were split into after
    // they were laid out in one tall column (see [`move_atomics_to_columns`]).
    let column_fragments = root
        .multicol_fragments
        .clone()
        .filter(|_| !vertical_root && lines.fragmentainer_line_ranges.is_none());
    let ruby_containers = root.ruby_containers.clone();
    let style = tree.physical_style(idx);
    let border = style.border().resolve_or_zero(Some(border_box.width));
    let padding = style.padding().resolve_or_zero(Some(border_box.width));
    // The containing block: the root's padding box.
    let root_cb = PaddingBox {
        x: border.left,
        y: border.top,
        width: (border_box.width - border.left - border.right).max(0.0),
        height: (border_box.height - border.top - border.bottom).max(0.0),
    };
    if positioned.is_empty() {
        output.oof_positioning_area = Some(OofPositioningArea {
            size: Size {
                width: root_cb.width,
                height: root_cb.height,
            },
            offset: Point {
                x: root_cb.x,
                y: root_cb.y,
            },
        });
        return;
    }
    #[cfg(test)]
    tests::OOF_PLACE_CALLS.with(|count| count.set(count.get() + 1));
    let content_left = border.left + padding.left;
    let content_top = border.top + padding.top;
    let content_right = border_box.width - border.right - padding.right;
    // The kinds of the boxes in document order, for the boxes without an
    // anchor.
    let mut box_order: Option<Vec<(usize, IfcBoxKind)>> = None;
    // A single target keeps the early-exit scan and avoids index allocations.
    let anchors = (positioned.len() > 1).then(|| first_anchors(tree, &lines));
    let mut fallback = None;

    let owner = tree.ifc_source_owner(idx);
    // The inline-level boxes that stay out of the lines after them, found
    // when a box with an anchor needs them.
    let mut before_floats: Option<HashMap<usize, f32>> = None;
    // The static block offsets of the boxes without an anchor, found when
    // such a box needs them.
    let mut among_generated: Option<HashMap<usize, (f32, Option<usize>)>> = None;
    // The boxes in the anonymous blocks that hold the line content of the
    // children, found when a box without an anchor needs them.
    let mut beside_inline: Option<HashSet<usize>> = None;
    // The padding boxes of the inline elements on the lines, made when a box
    // needs them.
    let mut inline_boxes: Option<oof_index::InlinePaddingBoxes> = None;
    // The root's own style, for the boxes that take a static position.
    let mut container_style = None;
    let mut candidates = OofCandidates::new();
    // The lines that inline-level boxes without an anchor sit on, made when a
    // box needs them.
    let mut hypothetical: Option<HypotheticalLines<'_>> = None;
    for node in positioned {
        let inline_cb = positioned_inline_ancestor(tree, idx, owner, node)
            .and_then(|inline| {
                let boxes = inline_boxes.get_or_insert_with(|| {
                    let content = shodo::geometry::PhysicalSize {
                        width: if vertical_root {
                            (border_box.width - content_left - border.right - padding.right)
                                .max(0.0)
                        } else {
                            lines.width
                        },
                        height: (border_box.height - content_top - border.bottom - padding.bottom)
                            .max(0.0),
                    };
                    oof_index::InlinePaddingBoxes::new(super::inline_boxes::inline_box_pieces(
                        &lines.lines,
                        writing_mode,
                        content,
                        &ruby_containers,
                        |_| None,
                    ))
                });
                boxes.padding_box(tree, (idx, owner), inline, |line| {
                    super::positioned_runs::block_shift(writing_mode, lines.shift_of(line))
                })
            })
            .map(|inline| {
                let offset_of = |id| {
                    tree.nodes[idx]
                        .ifc
                        .as_ref()
                        .and_then(|root| root.relative_offset(id))
                };
                let (dx, dy) = relative_offset_of(tree, idx, owner, offset_of, node);
                PaddingBox {
                    x: content_left + inline.x + dx,
                    y: content_top + inline.y + dy,
                    ..inline
                }
            });
        let anchor = anchors.as_ref().map_or_else(
            || find_oof_anchor(tree, &lines, node),
            |anchors| anchors.get(&node).copied(),
        );
        let inline_level = tree.has_inline_static_position(node);
        // The box's static position along the root's block axis, from the
        // content box's block-start edge.
        // A box without an anchor is placed among the block-level boxes in
        // document order.
        let among = anchor
            .is_none()
            .then(|| {
                among_generated
                    .get_or_insert_with(|| offsets_in_document_order(tree, &lines, idx))
                    .get(&node)
                    .copied()
            })
            .flatten();
        let (block_offset, preceding_line) = if let Some(offset) = among {
            offset
        } else if anchor.is_none() && anchors.is_some() {
            fallback
                .get_or_insert_with(|| {
                    let boxes = tree.nodes[idx]
                        .ifc
                        .as_ref()
                        .map_or(&[][..], |root| root.boxes.as_slice());
                    StaticFallbackIndex::new(&lines, boxes)
                })
                .place(node)
        } else {
            if anchor.is_none() && box_order.is_none() {
                box_order = tree.nodes[idx]
                    .ifc
                    .as_ref()
                    .map(|root| root.boxes.iter().map(|b| (b.node, b.kind)).collect());
            }
            static_block_offset(
                &lines,
                box_order.as_deref().unwrap_or_default(),
                node,
                anchor.map(|(index, position, _)| (index, position)),
                inline_level,
            )
        };
        // A box that stays out of the lines after it sits where a block-level
        // box would: below the block it follows, before the floats after it
        // move the lines down.
        let out_of_lines = (inline_level && anchor.is_some())
            .then(|| {
                before_floats
                    .get_or_insert_with(|| boxes_before_floats_after_a_block(tree, idx, &lines))
                    .get(&node)
                    .copied()
            })
            .flatten();
        let block_offset = out_of_lines.unwrap_or(block_offset);
        // The columns move a box with the line it sits on.
        let (dx, dy) = match (column_fragments.as_deref(), anchor) {
            (Some(fragments), Some((line, ..))) => column_shift(&lines, fragments, line),
            _ => (0.0, 0.0),
        };
        // A box that was inline-level extends from its anchor the way the
        // text there reads. One out of the lines sits on a line of its own.
        let inline_anchor = anchor
            .filter(|_| inline_level && out_of_lines.is_none())
            .map(|(index, position, odd_level)| {
                (
                    position,
                    odd_level.unwrap_or_else(|| {
                        anchor_has_odd_level(&lines.lines[index], position, rtl)
                    }),
                )
            });
        // A box that was inline-level but has no anchor sits on a line of its
        // own, which the lines do not hold: where along it, from the line-left
        // edge of the content box, with the edge of the box that goes there.
        let own_line = (inline_anchor.is_none() && inline_level).then(|| {
            let in_inline_box = has_inline_ancestor(tree, idx, owner, node)
                || beside_inline
                    .get_or_insert_with(|| boxes_in_anonymous_line_blocks(tree, idx))
                    .contains(&node);
            hypothetical
                .get_or_insert_with(|| HypotheticalLines::new(&lines, tree, (idx, owner)))
                .anchor(node, in_inline_box, block_offset, preceding_line)
        });
        let static_spot = if vertical_root {
            vertical_static_position(
                writing_mode,
                rtl,
                inline_anchor,
                own_line,
                block_offset,
                (content_left, content_top),
                (content_right, lines.width),
            )
        } else {
            let x = match (inline_anchor, own_line) {
                (Some((position, odd_level)), _) => AxisStaticPosition::from_edge(
                    content_left
                        + if rtl {
                            lines.width - position
                        } else {
                            position
                        },
                    if odd_level {
                        AxisStaticEdge::End
                    } else {
                        AxisStaticEdge::Start
                    },
                ),
                (None, Some((at, edge))) => AxisStaticPosition::from_edge(content_left + at, edge),
                // Any other box starts at the inline-start edge of the content
                // box: the right one in a right-to-left root.
                (None, None) if rtl => {
                    AxisStaticPosition::from_edge(content_left + lines.width, AxisStaticEdge::End)
                }
                (None, None) => AxisStaticPosition::from_edge(content_left, AxisStaticEdge::Start),
            };
            Point {
                x,
                y: AxisStaticPosition::from_edge(content_top + block_offset, AxisStaticEdge::Start),
            }
        };
        let static_spot = shifted_static_position(static_spot, dx, dy);
        let Some(cb) = inline_cb.map(|cb| PaddingBox {
            x: cb.x + dx,
            y: cb.y + dy,
            ..cb
        }) else {
            let position = if tree.nodes[node].position() == &PositionValue::Fixed {
                OofPosition::Fixed
            } else {
                OofPosition::Absolute
            };
            // A box that was block-level sits where a block would be there
            // and is aligned in the static-position rectangle of the content
            // box like the children of a block without lines. A box that was
            // inline-level keeps to the point of its anchor.
            let static_position = if inline_level {
                static_spot
            } else if vertical_root {
                let rl = matches!(
                    writing_mode,
                    WritingMode::VerticalRl | WritingMode::SidewaysRl
                );
                // The box is aligned by `justify-self` along the inline axis
                // and by `align-self` along the block axis, as in a
                // horizontal root, and the block axis is then laid on the
                // physical x axis.
                let aligned = crate::layout::dispatch::block_flow::aligned_static_position(
                    container_style.get_or_insert_with(|| {
                        crate::layout::dispatch::block_flow::style_input::physical(tree, idx)
                    }),
                    &crate::layout::dispatch::block_flow::style_input::physical(tree, node),
                    if rtl != (writing_mode == WritingMode::SidewaysLr) {
                        values::Direction::Rtl
                    } else {
                        values::Direction::Ltr
                    },
                    Line {
                        start: content_top,
                        end: content_top + lines.width,
                    },
                    if rl {
                        block_offset
                    } else {
                        content_left + block_offset
                    },
                );
                Point {
                    x: if rl {
                        crate::layout::dispatch::reverse_static_position(aligned.y, content_right)
                    } else {
                        aligned.y
                    },
                    y: aligned.x,
                }
            } else {
                crate::layout::dispatch::block_flow::aligned_static_position(
                    container_style.get_or_insert_with(|| {
                        crate::layout::dispatch::block_flow::style_input::physical(tree, idx)
                    }),
                    &crate::layout::dispatch::block_flow::style_input::physical(tree, node),
                    if rtl {
                        values::Direction::Rtl
                    } else {
                        values::Direction::Ltr
                    },
                    Line {
                        start: content_left + dx,
                        end: content_left + dx + lines.width,
                    },
                    content_top + block_offset + dy,
                )
            };
            candidates.push(OofCandidate {
                node: NodeId::from(node),
                order: tree.nodes[node].layout.order,
                position,
                static_position,
            });
            continue;
        };
        let child = tree.physical_style(node);
        let (child_margin, child_inset) = (child.margin(), child.inset());
        // Two auto margins share the free space between the insets equally.
        // In the root's block axis that holds even when the space is
        // negative (CSS 2.1 §10.6.4); in its inline axis negative space
        // goes to the end margin instead (§10.3.7).
        let auto_vertical_margins = child_margin.top.is_auto() && child_margin.bottom.is_auto();
        let auto_horizontal_margins = child_margin.left.is_auto() && child_margin.right.is_auto();
        let margin = child_margin.map(|margin| margin.resolve(Some(cb.width)).unwrap_or(0.0));
        let horizontal = |value: LengthPercentageAuto| value.maybe_resolve(Some(cb.width));
        let vertical = |value: LengthPercentageAuto| value.maybe_resolve(Some(cb.height));
        let (left, right) = (horizontal(child_inset.left), horizontal(child_inset.right));
        let (top, bottom) = (vertical(child_inset.top), vertical(child_inset.bottom));
        let width = used_block_width(tree, node, cb.width).or(match (left, right) {
            (Some(left), Some(right)) => {
                Some((cb.width - left - right - margin.left - margin.right).max(0.0))
            }
            _ => None,
        });
        let height = child
            .size()
            .height
            .maybe_resolve(Some(cb.height))
            .or(match (top, bottom) {
                (Some(top), Some(bottom)) => {
                    Some((cb.height - top - bottom - margin.top - margin.bottom).max(0.0))
                }
                _ => None,
            });
        let available =
            (cb.width - margin.left - margin.right - left.unwrap_or(0.0) - right.unwrap_or(0.0))
                .max(0.0);
        let node_id = NodeId::from(node);
        let inputs = LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::ContentSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size { width, height },
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            parent_size: Size {
                width: Some(cb.width),
                height: Some(cb.height),
            },
            available_space: Size {
                width: AvailableSpace::Definite(available),
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let output = crate::layout::dispatch::content_limits::with_oof_child_content_limits(
            tree,
            node_id,
            inputs,
            |tree, node_id, inputs| tree.compute_child_layout(node_id, inputs),
        );
        let x = match (left, right) {
            (Some(left), Some(right)) if auto_horizontal_margins => {
                let free_space = cb.width - left - right - output.size.width;
                if vertical_root || free_space >= 0.0 {
                    cb.x + left + free_space / 2.0
                } else if rtl {
                    cb.x + cb.width - right - output.size.width
                } else {
                    cb.x + left
                }
            }
            (Some(left), _) => cb.x + left + margin.left,
            (None, Some(right)) => cb.x + cb.width - right - output.size.width - margin.right,
            (None, None) => start_of(static_spot.x, output.size.width, margin.left, margin.right),
        };
        let y = match (top, bottom) {
            (Some(top), Some(bottom)) if auto_vertical_margins => {
                let free_space = cb.height - top - bottom - output.size.height;
                if !vertical_root || free_space >= 0.0 {
                    cb.y + top + free_space / 2.0
                } else if rtl {
                    cb.y + cb.height - bottom - output.size.height
                } else {
                    cb.y + top
                }
            }
            (Some(top), _) => cb.y + top + margin.top,
            (None, Some(bottom)) => cb.y + cb.height - bottom - output.size.height - margin.bottom,
            (None, None) => start_of(static_spot.y, output.size.height, margin.top, margin.bottom),
        };
        commit_child_layout(tree, node, &output, Point { x, y }, cb.width);
    }
    if !candidates.is_empty() {
        output.oof_candidates.append(&mut candidates);
    }
    if !output.oof_candidates.is_empty() {
        output.oof_positioning_area = Some(OofPositioningArea {
            size: Size {
                width: root_cb.width,
                height: root_cb.height,
            },
            offset: Point {
                x: root_cb.x,
                y: root_cb.y,
            },
        });
    }
}

/// Intrinsic widths of the root's boxes.
pub(crate) struct BoxIntrinsics {
    /// What the engine takes for atomic inlines and floats.
    pub(crate) engine: AtomicIntrinsics,
    /// The widest min- and max-content margin-box width of the block
    /// children. The engine breaks a line at a block child and does not size
    /// it, so the paragraph's widths are at least these.
    pub(crate) blocks: (f32, f32),
}

impl BoxIntrinsics {
    pub(crate) const EMPTY: Self = Self {
        engine: AtomicIntrinsics::EMPTY,
        blocks: (0.0, 0.0),
    };
}

/// Min- and max-content inline extents of the root's boxes, for the
/// paragraph's intrinsic sizes. Each box is measured without changing layout.
///
/// The paragraph's inline extent is what these widths decide, so a box
/// cannot refer to it: its percentage margins and paddings count as zero, and
/// its percentage sizes along the inline axis as `auto` and as no limit (CSS
/// Sizing 3 §5.2.1). A replaced element does the same for its max-content
/// contribution, and resolves those percentages against zero for its
/// min-content one, so the room the paragraph has does not change them.
///
/// `percent_height` is the root's definite content-box height, the basis a
/// box's percentage height resolves against while its width is measured: it
/// sizes a replaced box through its aspect ratio. A vertical paragraph
/// measures along the block axis of its boxes and passes none; it passes the
/// root's definite physical content width as `physical_width` instead, the
/// basis a box's percentage width resolves against while its height is
/// measured. A float, an atomic inline or a block child that lays out across
/// its lines is measured at the width it fits in that width, or in the page
/// area's while it is not known (CSS Writing Modes 4 §7.3.1): it contributes
/// the height it has there, whether the contribution is min-content or
/// max-content.
pub(crate) fn intrinsics_of_boxes(
    tree: &mut LayoutSession<'_>,
    idx: usize,
    inline_basis: Option<f32>,
    percent_height: Option<f32>,
    physical_width: Option<f32>,
) -> BoxIntrinsics {
    let writing_mode = tree.nodes[idx]
        .ifc
        .as_ref()
        .map_or(WritingMode::HorizontalTb, |root| root.writing_mode);
    let vertical = matches!(
        writing_mode,
        WritingMode::VerticalRl
            | WritingMode::VerticalLr
            | WritingMode::SidewaysRl
            | WritingMode::SidewaysLr
    );
    let boxes = tree.nodes[idx]
        .ifc
        .as_ref()
        .map(|root| root.boxes.clone())
        .unwrap_or_default();
    let mut intrinsics = BoxIntrinsics {
        engine: AtomicIntrinsics::new(),
        blocks: (0.0, 0.0),
    };
    if let Some(root) = tree.nodes[idx].ifc.as_ref() {
        // The generated blocks that a vertical paragraph does not set in
        // take nothing from its inline extent.
        for width in root
            .generated_blocks
            .iter()
            .filter(|block| !vertical || block.on_root_axes)
            .map(generated_blocks::GeneratedBlock::intrinsic_width)
        {
            intrinsics.blocks.0 = intrinsics.blocks.0.max(width);
            intrinsics.blocks.1 = intrinsics.blocks.1.max(width);
        }
        for &(id, size) in root.marker_atomic.iter().chain(&root.generated_atomics) {
            intrinsics.engine.insert_atomic(
                id,
                AtomicIntrinsic {
                    min_content: size.inline_size,
                    max_content: size.inline_size,
                },
            );
        }
        // Percentages count as zero, as the width they resolve against is
        // not known yet.
        for generated in root.generated_boxes.iter() {
            let size = generated.size(None, (None, None), root.writing_mode, root.rtl);
            let extent = size.inline_size + size.margins.inline_sum();
            intrinsics.engine.insert_atomic(
                shodo::node::NodeId(generated.id),
                AtomicIntrinsic {
                    min_content: extent,
                    max_content: extent,
                },
            );
        }
    }
    // The room that a vertical float or atomic inline of a horizontal paragraph
    // fits its lines in is cut at the `max-height` of the paragraph's root.
    let height_cap = (!vertical).then(|| max_height_cap(tree, idx)).flatten();
    // And the room a horizontal one of a vertical paragraph fits its width in
    // is cut at the `max-width` of the root.
    let width_cap = vertical.then(|| max_width_cap(tree, idx)).flatten();
    for b in boxes {
        let replaced = crate::paint_rules::is_replaced_element(tree.document, b.node);
        let percent = if !replaced {
            PercentSize::Initial
        } else if tree.nodes[b.node].svg_width_follows_available {
            PercentSize::Zero
        } else {
            PercentSize::Replaced
        };
        // The width a percentage margin refers to is what these contributions
        // decide, so it counts as zero for a replaced box as for any other.
        let margin_basis = 0.0;
        match b.kind {
            IfcBoxKind::Float => {
                let margin = resolved_margins(tree, b.node, margin_basis);
                let (min_content, max_content) = if vertical {
                    // A float of a vertical paragraph sits along its lines:
                    // its height is the extent it takes there.
                    let across = across_lines_of_child(
                        tree,
                        b.node,
                        margin,
                        physical_width,
                        width_cap,
                        inline_basis.unwrap_or(0.0),
                    );
                    content_heights(
                        tree,
                        b.node,
                        percent,
                        physical_width,
                        margin.top + margin.bottom,
                        false,
                        across,
                    )
                } else {
                    content_widths(
                        tree,
                        b.node,
                        percent,
                        percent_height,
                        margin.left + margin.right,
                        false,
                        across_lines_of_orthogonal(
                            tree,
                            b.node,
                            margin,
                            percent_height,
                            height_cap,
                        ),
                    )
                };
                let style = tree.physical_style(b.node);
                let side = match FloatDirection::from_float(style.float()) {
                    Some(FloatDirection::Right) => FloatSide::Right,
                    _ => FloatSide::Left,
                };
                let clear = match style.clear() {
                    Clear::None => FloatClear::None,
                    Clear::Left => FloatClear::Left,
                    Clear::Right => FloatClear::Right,
                    Clear::Both => FloatClear::Both,
                };
                intrinsics.engine.insert_float(
                    shodo::node::NodeId(b.node as u64),
                    FloatIntrinsic {
                        min_content,
                        max_content,
                        side,
                        clear,
                    },
                );
            }
            // Out of flow: no part of the paragraph's widths.
            IfcBoxKind::OutOfFlow => {}
            IfcBoxKind::Block => {
                let margin = resolved_margins(tree, b.node, margin_basis);
                // Only a block in the root's formatting context has margins
                // that collapse with its content's; the others are laid out
                // as formatting-context roots.
                let margins_collapse = if vertical {
                    shares_vertical_root_context(tree, b.node, writing_mode)
                } else {
                    in_the_roots_formatting_context(tree, b.node)
                };
                let (min_content, max_content) = if vertical {
                    // A horizontal block child is an orthogonal flow, whose
                    // height is measured at its fit-content width in the room
                    // the root leaves it, as it is laid out.
                    let room =
                        physical_width.map(|width| (width - margin.left - margin.right).max(0.0));
                    let parent_size = Size {
                        width: physical_width,
                        height: inline_basis,
                    };
                    // A vertical multicol paragraph is laid out on horizontal
                    // axes, but its lines run along the root's, so its extent
                    // along them is its inline size, which the min-content
                    // and max-content constraints decide like the root's own
                    // lines.
                    let along_root_lines = tree.nodes[b.node].multicol.is_some()
                        && tree.nodes[b.node].ifc.is_some()
                        && tree.nodes[b.node].used_writing_mode.is_vertical();
                    let across = if along_root_lines {
                        AcrossLines::MaxContent
                    } else {
                        orthogonal_fit_content_width(tree, b.node, room, parent_size)
                            .map_or(AcrossLines::MaxContent, AcrossLines::Width)
                    };
                    content_heights(
                        tree,
                        b.node,
                        percent,
                        physical_width,
                        margin.top + margin.bottom,
                        margins_collapse,
                        across,
                    )
                } else {
                    content_widths(
                        tree,
                        b.node,
                        percent,
                        percent_height,
                        margin.left + margin.right,
                        margins_collapse,
                        AcrossLines::MaxContent,
                    )
                };
                intrinsics.blocks.0 = intrinsics.blocks.0.max(min_content);
                intrinsics.blocks.1 = intrinsics.blocks.1.max(max_content);
            }
            IfcBoxKind::Atomic => {
                let margin = resolved_margins(tree, b.node, margin_basis);
                let (min_content, max_content) = if vertical {
                    let across = across_lines_of_child(
                        tree,
                        b.node,
                        margin,
                        physical_width,
                        width_cap,
                        inline_basis.unwrap_or(0.0),
                    );
                    content_heights(
                        tree,
                        b.node,
                        percent,
                        physical_width,
                        margin.top + margin.bottom,
                        false,
                        across,
                    )
                } else {
                    content_widths(
                        tree,
                        b.node,
                        percent,
                        percent_height,
                        margin.left + margin.right,
                        false,
                        across_lines_of_orthogonal(
                            tree,
                            b.node,
                            margin,
                            percent_height,
                            height_cap,
                        ),
                    )
                };
                intrinsics.engine.insert_atomic(
                    shodo::node::NodeId(b.node as u64),
                    AtomicIntrinsic {
                        min_content,
                        max_content,
                    },
                );
            }
        }
    }
    intrinsics
}

/// Min- and max-content margin-box width of `node`, measured without changing
/// its layout. `margins_collapse` is whether the box's own vertical margins
/// may collapse with its content's, as they do for a block in the root's
/// formatting context; floats, atomic inlines and the other blocks establish a
/// formatting context of their own and do not.
///
/// The width the percentages of the box refer to is not known yet: the
/// contributions decide it. `percent` says how its percentage width and limits
/// are read meanwhile.
fn content_widths(
    tree: &mut LayoutSession<'_>,
    node: usize,
    percent: PercentSize,
    percent_height: Option<f32>,
    margins_x: f32,
    margins_collapse: bool,
    across: AcrossLines,
) -> (f32, f32) {
    let max_content = Size {
        width: (percent == PercentSize::Zero).then_some(0.0),
        height: percent_height,
    };
    let basis = ContributionBasis {
        max_content,
        min_content: Size {
            width: (percent != PercentSize::Initial).then_some(0.0),
            ..max_content
        },
    };
    content_sizes_on_axis(
        tree,
        node,
        basis,
        margins_x,
        RequestedAxis::Horizontal,
        margins_collapse,
        across,
    )
}

/// The extents along the lines of a vertical paragraph, as [`content_widths`]
/// measures the widths of a horizontal one: `percent` says how the percentage
/// heights of the box are read, and `physical_width` is what its percentage
/// widths resolve against.
fn content_heights(
    tree: &mut LayoutSession<'_>,
    node: usize,
    percent: PercentSize,
    physical_width: Option<f32>,
    margins_y: f32,
    margins_collapse: bool,
    across: AcrossLines,
) -> (f32, f32) {
    let max_content = Size {
        width: physical_width,
        height: None,
    };
    let basis = ContributionBasis {
        max_content,
        min_content: Size {
            height: (percent != PercentSize::Initial).then_some(0.0),
            ..max_content
        },
    };
    content_sizes_on_axis(
        tree,
        node,
        basis,
        margins_y,
        RequestedAxis::Vertical,
        margins_collapse,
        across,
    )
}

/// How the percentage size of a box along the axis it contributes on is read
/// while the contribution is measured (CSS Sizing 3 §5.2.1).
#[derive(Clone, Copy, PartialEq)]
enum PercentSize {
    /// A box that is not replaced: a percentage width, height or limit reads
    /// as the initial value of its property, `auto` or no limit, in both
    /// contributions.
    Initial,
    /// A replaced box: the percentages resolve against zero in its min-content
    /// contribution, and read as the initial value in its max-content one,
    /// which is its natural size.
    Replaced,
    /// A replaced box that has no natural width, an `<svg>` with a `viewBox`
    /// only: the width that stands in for its `auto` one is the room its
    /// parent offers, which is zero in both contributions.
    Zero,
}

/// What the percentage sizes of a box refer to while its two contributions
/// are measured.
#[derive(Clone, Copy)]
struct ContributionBasis {
    /// For the max-content contribution.
    max_content: Size<Option<f32>>,
    /// For the min-content contribution.
    min_content: Size<Option<f32>>,
}

/// The room a box that a paragraph measures along its lines is offered across
/// them: the width for a vertical paragraph, the height for a horizontal one.
#[derive(Clone, Copy)]
enum AcrossLines {
    /// Its max-content size across the lines: the box lays out on the
    /// paragraph's axes, and its extent along the lines is what is measured.
    MaxContent,
    /// It shrinks to fit this room: an orthogonal flow whose extent along the
    /// lines is its block size at that fit, a horizontal atomic inline of a
    /// vertical paragraph or a vertical one of a horizontal paragraph.
    Room(f32),
    /// This used width, settled already (a vertical paragraph).
    Width(f32),
}

/// Min- and max-content extents of `node` along `axis`, against the sizes its
/// percentages resolve against in each.
///
/// The box is measured with the margin-collapsing mode its layout runs in:
/// Taffy keeps the entries of one mode per node and drops them all when a
/// result of another mode is stored, so a measurement in a mode the layout
/// does not use empties the cache of a box on every probe.
fn content_sizes_on_axis(
    tree: &mut LayoutSession<'_>,
    node: usize,
    basis: ContributionBasis,
    margins: f32,
    axis: RequestedAxis,
    margins_collapse: bool,
    across: AcrossLines,
) -> (f32, f32) {
    let vertical = axis == RequestedAxis::Vertical;
    let (known_width, width_space) = match across {
        AcrossLines::MaxContent => (None, AvailableSpace::MaxContent),
        AcrossLines::Room(room) => (None, AvailableSpace::Definite(room)),
        AcrossLines::Width(width) => (Some(width), AvailableSpace::Definite(width)),
    };
    // A replaced box that states `height: stretch` fills the definite height
    // of the root, less its margins, as it does once it is laid out: its width
    // along the ratio follows from that height.
    let known_height = basis
        .max_content
        .height
        .filter(|_| {
            !vertical
                && matches!(
                    tree.physical_style(node).size().height.expand(),
                    ExpandedDimension::Stretch
                )
                && crate::paint_rules::is_replaced_element(tree.document, node)
        })
        .map(|room| {
            let margin = resolved_margins(tree, node, 0.0);
            (room - margin.top - margin.bottom).max(0.0)
        });
    let measure = |tree: &mut LayoutSession<'_>, available: AvailableSpace| {
        let parent_size = if available == AvailableSpace::MinContent {
            basis.min_content
        } else {
            basis.max_content
        };
        let output = tree.compute_child_layout(
            NodeId::from(node),
            LayoutInput {
                run_mode: RunMode::ComputeSize,
                sizing_mode: SizingMode::InherentSize,
                axis,
                known_dimensions: Size {
                    width: known_width,
                    height: known_height,
                },
                known_dimensions_are_definite: Size {
                    width: true,
                    height: true,
                },
                parent_size,
                available_space: if vertical {
                    Size {
                        width: width_space,
                        height: available,
                    }
                } else {
                    Size {
                        width: available,
                        height: match across {
                            AcrossLines::Room(room) => AvailableSpace::Definite(room),
                            _ => AvailableSpace::MaxContent,
                        },
                    }
                },
                vertical_margins_are_collapsible: Line {
                    start: margins_collapse,
                    end: margins_collapse,
                },
            },
        );
        if vertical {
            output.size.height + margins
        } else {
            output.size.width + margins
        }
    };
    let parent_height = basis.max_content.height.filter(|_| !vertical);
    measure_against_parent_height(tree, node, parent_height, |tree| {
        // The extent of a box across the lines is its block size, which
        // neither the min-content nor the max-content constraint changes.
        if matches!(across, AcrossLines::MaxContent) {
            (
                measure(tree, AvailableSpace::MinContent),
                measure(tree, AvailableSpace::MaxContent),
            )
        } else {
            let extent = measure(tree, AvailableSpace::MaxContent);
            (extent, extent)
        }
    })
}

#[cfg(test)]
mod tests;
