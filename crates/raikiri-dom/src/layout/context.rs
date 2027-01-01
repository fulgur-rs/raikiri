use std::cell::RefMut;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};

use crate::document::Document;
use crate::fragment::FragmentationContext;
use crate::layout::LayoutWarn;
use crate::layout::protocol::{self, LayoutInput};
use crate::layout::taffy_adapter::GridInfo;
use crate::layout::taffy_adapter::algorithms::baseline_lines::LineRoom;
use crate::node::arena::BoxKey;
use raikiri_layout_geometry::{Point, Size};

/// See [`LayoutContext::ifc_probe_widths`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct IfcProbeWidths {
    pub(crate) min_content: f32,
    pub(crate) max_content: f32,
    pub(crate) answered: f32,
}

/// A line the page walk moved down past a page edge while its paragraph was
/// broken beside floats.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineGapNote {
    /// The paragraph.
    pub(crate) root: usize,
    /// The line's index in the paragraph.
    pub(crate) line: usize,
    /// The line's block offset from the paragraph's content-box top, as
    /// layout put it.
    pub(crate) top: f32,
    /// How far the walk moved the line.
    pub(crate) delta: f32,
    /// Whether the walk noted earlier lines of the same paragraph, and the
    /// lines from the first of them through this one break the same once the
    /// gaps above them move them down: the floats beside each are the same
    /// where it lands. The walk then moved this line from where layout puts
    /// it with those gaps, so its gap is planned with theirs.
    pub(crate) follows: bool,
}

/// The grid lines of each in-flow item of a grid container, by item.
pub(crate) type ItemLines = Vec<(usize, crate::layout::taffy_adapter::GridItemLines)>;

// The next task routes layout entrypoints through these types.
#[derive(Debug, Default)]
pub(crate) struct LayoutContext {
    pub(super) prebroken: HashMap<shodo::BreakToken, super::ifc::prebreak::Prepared>,
    pub(crate) layout_warnings: Vec<LayoutWarn>,
    pub(crate) table_layout_error: Option<String>,
    pub(super) table_cache: super::table::cache::TableCache,
    pub(crate) ifc_width_probe: bool,
    // Independent warning sink for the first intrinsic scan of plain text.
    // Allocate it only for layouts that actually measure these widths.
    pub(super) intrinsic_cx: Option<Box<shodo::LayoutContext>>,
    /// What the paragraph answering the last width-only probe would answer
    /// under min-content and under max-content, and what it did answer.
    pub(crate) ifc_probe_widths: Option<IfcProbeWidths>,
    /// Intrinsic widths measured for table cells that hold one plain
    /// paragraph, with the cache generation they were measured in. A block
    /// measures a table's width and then lays the table out; both size the
    /// columns from the same cells.
    pub(super) cell_paragraph_widths: super::table::CellParagraphWidths,
    /// The table and the inputs of a measure whose caller reads only the
    /// width. That table, laid out with those inputs, answers with its width
    /// before it sizes its rows; any other layout leaves this alone.
    pub(crate) table_width_probe: Option<(usize, super::protocol::LayoutInput)>,
    pub(crate) fragmentation_stack: Vec<FragmentationContext>,
    /// Placements and completed empty boxes retained from the preceding page walk.
    pub(crate) float_resumptions: super::page_pipeline::float_resumption::Plan,
    /// Floats taking a preceding normal-flow break, with the flow resumed beside them.
    pub(crate) float_resumption_candidates: Vec<(usize, usize)>,
    /// Floats whose content the page walk moved down past page edges, so
    /// that they grew, and how the lines beside them moved (see
    /// [`LineGrowth`](super::page_pipeline::float_resumption::LineGrowth)).
    pub(crate) float_line_growth:
        HashMap<usize, super::page_pipeline::float_resumption::LineGrowth>,
    /// How far the page walk moved the top of each float it placed, for
    /// `float_line_growth`.
    pub(crate) float_start_shifts: HashMap<usize, f32>,
    /// How far the page walk moved the lines of each paragraph past page
    /// edges, in all, for `float_line_growth`.
    pub(crate) paragraph_line_moves: HashMap<usize, f32>,
    /// The floats whose content the page walk moved whole to a later page by
    /// moving their first lines: they get no line extent.
    pub(crate) floats_moved_whole: HashSet<usize>,
    /// Floats that a forced break at the end of the content of the boxes
    /// around them sends to the next page, each with the outermost of those
    /// boxes: only floats follow the break inside that box.
    pub(crate) float_break_closers: HashMap<usize, usize>,
    /// The float right after a forced break, before the text that follows
    /// it, keyed by the block whose end the break follows: the lines after
    /// that block start where the float does when the page walk planned the
    /// float a top beside an earlier float (see `float_resumption`).
    pub(crate) line_break_floats: HashMap<usize, usize>,
    /// The floats of `float_break_closers` whose box the page walk ended on
    /// the page the break leaves, each with the lowest top it takes, local
    /// to its parent: where that box ends.
    pub(crate) floats_after_closed_edges: Vec<(usize, f32)>,
    /// Floats the page walk moved whole to a later page without a forced
    /// break, in the order it moved them.
    pub(crate) pushed_floats: Vec<usize>,
    /// Each float of a paragraph with that paragraph and the index of the
    /// line it comes in with: the line it is placed on or below, or the line
    /// it waits for. A paragraph broken into fragmentainers keeps none.
    pub(crate) float_anchors: HashMap<usize, (usize, usize)>,
    /// The floats in `float_anchors` by their paragraph, so a paragraph laid
    /// out again drops only its own.
    pub(crate) anchored_floats: HashMap<usize, Vec<usize>>,
    /// Boxes after a forced break that clearance took past the top of the
    /// page the break opens, below an earlier float that runs on onto that
    /// page, each with the top the walk found for it there: the border-box
    /// top of a block, or the margin-box top of a float.
    pub(crate) forced_break_tops: Vec<(usize, f32)>,
    /// Blocks the page walk moved whole to a later page without a forced
    /// break, away from the floats their lines were broken beside or moved
    /// below, each with
    /// how far it moved them and where its top was in the page flow before.
    pub(crate) pushed_flows: Vec<(usize, f32, f32)>,
    /// Blocks the page walk moved whole to a later page with their lines,
    /// but not away from floats beside them.
    pub(crate) flows_moved_otherwise: Vec<usize>,
    /// Each line the page walk moved down past a page edge while its
    /// paragraph was broken beside floats, in the order the walk moved them
    /// (see [`LineGapNote`]).
    pub(crate) line_gaps: Vec<LineGapNote>,
    /// Where the content box of each paragraph the page walk judged starts
    /// on its page, from the page's origin.
    pub(crate) paragraph_page_tops: HashMap<usize, f32>,
    /// Paragraphs that the page walk found starting elsewhere on their page
    /// than where the gaps planned for their lines were found.
    pub(crate) stale_line_gaps: Vec<usize>,
    /// Page origins chosen when a float takes a pending forced break.
    pub(crate) float_resumption_boundaries:
        HashMap<usize, super::page_pipeline::float_resumption::Boundary>,
    /// Whether each performed normal-flow child layout introduced clearance.
    pub(crate) block_clearance: HashMap<usize, bool>,
    /// Escaping struts that still adjoin the clearing box's own top margin.
    pub(crate) clearance_resumption_offsets: HashMap<usize, f32>,
    /// Whether the column container whose children are being laid out across
    /// its whole width lays them out again in its columns afterwards, so that
    /// whatever a column container inside them settles is redone and is not
    /// worked out now (see `compute_multicol_layout`).
    pub(crate) columns_relayout_pending: bool,
    /// How many column containers were left unsettled for the layout that
    /// follows (see `compute_multicol_layout`). A layout that moves it is not
    /// kept in the caches.
    pub(crate) columns_deferred_layouts: usize,
    /// How many layouts have been written into the arena so far. A measure
    /// during which it moves has laid out boxes inside the measured box again
    /// (a paragraph lays out its inline-blocks at each width it is measured
    /// at), so the final layout held for that box no longer stands for them
    /// (see `compute_child_layout_with_block_ctx`).
    pub(crate) arena_writes: u64,
    pub(crate) vertical_oof_containing_blocks: Vec<(usize, f32)>,
    /// Whether the out-of-flow boxes being positioned have a containing block
    /// on vertical axes, whose alignment properties name the other physical
    /// axes than the library assumes (see `with_oof_axes` in [`crate::layout::dispatch`]).
    pub(crate) oof_axes_vertical: bool,
    pub(crate) orthogonal_block_in_layout: Option<usize>,
    /// The table whose known height is an already measured wrapper height.
    pub(crate) table_wrapper_height_owner: Option<usize>,
    pub(crate) transposed_style_index: crate::layout::dispatch::TransposedStyleIndex,
    pub(crate) transposed_frame_serial: u64,
    /// Overflow conversion state of the innermost native algorithm.
    pub(crate) native_overflow: Option<super::taffy_adapter::algorithms::NativeOverflow>,
    pub(crate) transposed_blocks: Vec<crate::layout::dispatch::TransposedBlock>,
    pub(crate) block_item_percent_bases: Vec<(usize, Option<f32>)>,
    /// The height that the vertical items of each grid container being laid
    /// out fit their lines in, innermost last: the height of its content box
    /// where it is definite, else the height its `max-height` leaves where a
    /// column follows its items, else none (see `grid_item_content_height` in
    /// [`crate::layout::dispatch`]). Provisional areas in `grid_row_rooms`
    /// take precedence once measured.
    pub(crate) grid_inner_heights: Vec<(usize, Option<f32>)>,
    /// Provisional row-area heights by grid owner and in-flow item. An empty
    /// entry marks a grid whose row measurement is already running.
    pub(crate) grid_row_rooms: Vec<(usize, Vec<(usize, f32)>)>,
    /// The length added to the left margin of each grid item that shares a
    /// baseline with others along its column while its container is laid
    /// out, so that the column holds the room the alignment shifts it by
    /// (see `grid_baseline_shims` in
    /// [`crate::layout::taffy_adapter::algorithms`]).
    pub(crate) grid_baseline_shims: HashMap<usize, f32>,
    /// The grid lines of the in-flow items of each grid container whose
    /// baseline shims were looked for, by container and the input it was laid
    /// out under, so that the layout finding them runs once for each.
    pub(crate) grid_item_lines: Vec<(usize, crate::layout::protocol::LayoutInput, ItemLines)>,
    /// Owners whose size-only layout must also provide a first baseline.
    pub(crate) baseline_measure_owners: Vec<usize>,
    pub(crate) flex_item_percent_bases: Vec<(usize, Size<Option<f32>>)>,
    /// The inner inline size that a flex container on the axes of its vertical
    /// writing mode settled on from its items while it lays them out, by
    /// container, where it was given no inline size (see
    /// [`crate::layout::dispatch::flex_item_edge_basis`]).
    pub(crate) settled_flex_inline_sizes: Vec<(usize, f32)>,
    /// The layout-only boxes of `::before` and `::after` being laid out, each
    /// with the inline size of its containing block (see
    /// [`crate::layout::dispatch::generated_box_edge_basis`]).
    pub(crate) generated_box_percent_bases:
        Vec<(usize, crate::layout::dispatch::GeneratedBoxBasis)>,
    /// The table items of column flex containers being laid out whose flex
    /// base size has the height of their captions added to the height they
    /// state (see [`mod@crate::layout::dispatch`], its `caption_table_bases`):
    /// the height the container gives such an item is that of its whole
    /// wrapper box.
    pub(crate) caption_inclusive_bases: Vec<usize>,
    /// The flex containers being laid out at a main size that is definite
    /// for breaking their lines only: the size follows from their content,
    /// so the flexed main size of an item whose flex basis is not definite is
    /// not definite for the item's children either.
    pub(crate) content_sized_flex_mains: Vec<usize>,
    /// The grid items with a preferred aspect ratio whose content is being
    /// measured before the ratio carries its height over to their width (see
    /// `grid_ratio_content` in [`crate::layout::dispatch`]).
    pub(crate) grid_ratio_content: Vec<usize>,
    /// The grid containers the layout library is laying out, innermost last,
    /// each with the items whose style it has read there (see
    /// [`crate::layout::taffy_adapter::placing_grid`]).
    pub(crate) grid_placements: std::cell::RefCell<Vec<(usize, HashSet<usize>)>>,
    /// Original column contribution constraints and their isolated cache domains.
    pub(crate) column_cross_constraints:
        Vec<crate::layout::dispatch::column_cross_measure::Constraints>,
    pub(crate) size_contained_measure: Vec<usize>,
    /// The flex containers laid out with their items in their own main size,
    /// with the border-box height size containment gives each (see
    /// `contained_height_flex_layout` in [`crate::layout::dispatch`]).
    pub(crate) contained_flex_heights: Vec<(usize, f32)>,
    pub(crate) resolved_edge_bases: Vec<(usize, f32)>,
    /// The boxes being measured without their intrinsic `min-*` and `max-*`
    /// sizes (see `dispatch::content_limits`).
    pub(crate) content_limit_probes: Vec<usize>,
    /// The vertical boxes being measured for the inline size a keyword
    /// `min-height` or `max-height` stands for (see `dispatch::content_limits`).
    pub(crate) inline_limit_measures: Vec<usize>,
    /// The vertical boxes laid out at an inline size that their vertical
    /// paragraph root has already held within their keyword `min-height` and
    /// `max-height`, with the border-box sizes the root resolved those to (see
    /// `dispatch::content_limits`).
    pub(crate) inline_limits_from_parent:
        Vec<(usize, crate::layout::dispatch::content_limits::InlineBounds)>,
    /// The flex container whose intrinsic widths are being measured for its
    /// shrink-to-fit width, whose items are bounded by their flex base sizes
    /// meanwhile (see `with_flex_intrinsic_probe` in [`crate::layout::dispatch`]).
    /// A container asked for its min-content or max-content width in any other
    /// way bounds its items the same, whatever this holds.
    pub(crate) flex_intrinsic_probe: Option<usize>,
    /// The flex container whose content height is being measured to raise the
    /// height its aspect ratio gives it (see `ratio_height` in
    /// [`crate::layout::dispatch`]). The items it stretches add only their
    /// `min-height` to that measure meanwhile.
    pub(crate) ratio_height_probe: Option<usize>,
    /// Definite block sizes retained as percentage bases for the direct
    /// children of boxes being measured for intrinsic height limits.
    pub(crate) content_limit_percentage_height_bases: Vec<(usize, f32)>,
    /// Authored cell content heights retained for replaced descendants while
    /// the row pass measures the cell with an automatic height.
    pub(crate) table_cell_replaced_height_bases: Vec<(usize, f32)>,
    /// The `max-height` cap of each cell being laid out at its final width,
    /// which the layout of its contents drops from the cell's style but a
    /// vertical box in the cell still fits its lines in (see
    /// `layout_cell_contents` in [`crate::layout::table`]).
    pub(crate) table_cell_max_height_caps: Vec<(usize, f32)>,
    /// The content height that each cell being laid out, which states a
    /// length `height`, offers a vertical box in it to fit its lines in: the
    /// stated height while the row pass measures the cell with an automatic
    /// one, and the height of its row once it is placed (see
    /// `layout_cell_contents` in [`crate::layout::table`]).
    pub(crate) table_cell_orthogonal_rooms: Vec<(usize, f32)>,
    /// The vertical margins of the block children being laid out that their
    /// parent holds in, which a `stretch` height limit leaves out of its room
    /// (see [`crate::layout::dispatch::content_limits::HeldMargins`]).
    pub(crate) held_margins: Vec<crate::layout::dispatch::content_limits::HeldMargins>,
    /// The width or height each box measured for its keyword sizes, kept until
    /// a style the measure reads changes, and how many such layouts are
    /// running (see `dispatch::content_limits`).
    pub(crate) content_limit_measures:
        HashMap<crate::layout::dispatch::content_limits::MeasureKey, f32>,
    pub(crate) content_limit_depth: usize,
    /// The measures that hold a state only the running keyword-size layouts
    /// set up, dropped when the outermost of them ends.
    pub(crate) content_limit_transient_measures:
        Vec<crate::layout::dispatch::content_limits::MeasureKey>,
    /// How many keyword-size measures were laid out, for tests that check a
    /// box is not measured again.
    #[cfg(test)]
    pub(crate) content_limit_measure_runs: usize,
    /// The final layout inputs observed for out-of-flow candidates during a
    /// preliminary positioning pass, before their intrinsic limits are
    /// installed.
    pub(crate) oof_content_limit_inputs: Vec<HashMap<usize, LayoutInput>>,
    /// Nested candidate wrappers skip their own prepasses while an outer
    /// candidate wrapper is gathering unconstrained positioning inputs.
    pub(crate) oof_content_limit_prepass_depth: usize,
    /// What the grid algorithm reported for each grid container laid out so
    /// far. Only reports of grid layouts are stored.
    pub(crate) grid_layout_info: HashMap<usize, GridInfo>,
    /// The room the flex line of each baseline-aligned item gives it, by item,
    /// for each column flex container that wraps its items and was laid out
    /// last (see `inline_baseline::align_flex` in [`crate::layout::dispatch`]).
    pub(crate) flex_baseline_lines: HashMap<usize, HashMap<usize, LineRoom>>,
    /// The flex containers whose next layout records in
    /// [`Self::flex_item_lines`] the line of each of the items named here.
    pub(crate) flex_line_requests: HashMap<usize, HashSet<usize>>,
    /// The lines of the items each flex container in
    /// [`Self::flex_line_requests`] recorded when it was laid out last.
    pub(crate) flex_item_lines: HashMap<usize, FlexItemLines>,
    /// The cross size of the flex line a `stretch` cross-axis limit of an
    /// item resolves against while its container lays it out in that line,
    /// by item, with the physical axis of that size (`true` for the width).
    pub(crate) flex_line_stretch_rooms: HashMap<usize, (bool, f32)>,
    pub(super) table_item_captures: Vec<super::dispatch::table_items::Capture>,
    pub(crate) taffy_hoisted_children: HashMap<usize, Vec<protocol::NodeId>>,
    /// The root whose out-of-flow candidates are being recorded, and the
    /// candidates it hands to the library's positioning pass for the initial
    /// containing block (see `compute_root_layout_with_content_limits`).
    pub(crate) root_oof_capture: Option<RootOofCapture>,
    /// The block extent each vertical paragraph root with an auto block size
    /// settled on, by root and inline size (the bits of the physical height).
    /// It is a first guess for the next layout of the same root, and a wrong
    /// one is corrected like any other.
    pub(crate) vertical_block_size_seeds: HashMap<(usize, u32), f32>,
    /// The caches of the boxes that are laid out with a percentage width
    /// replaced by what it stands for, one for each way it is replaced (see
    /// [`LayoutSession::with_style_variant`]).
    pub(crate) variant_caches: super::cache_context::VariantCaches,
    /// The static positions of the boxes hoisted to a containing block on
    /// vertical axes that align `safe` in an axis, which that block aligns
    /// again once the library has positioned them (see
    /// `dispatch::vertical_oof::alignment`).
    pub(crate) safe_static_positions: HashMap<usize, Point<protocol::AxisStaticPosition>>,
    pub(crate) pagination_on_transposed_axes: bool,
    pub(crate) text_group: TextGroupScope,
    /// The least space a line leaves unfilled so far in the group being
    /// measured.
    pub(crate) text_group_shortest: Option<f32>,
    /// The next child layout is in the group's block formatting context
    /// although it gets no block context (a vertical block child), so it
    /// keeps the group.
    pub(crate) keep_text_group: bool,
    /// The layout being entered is such a child: its size cache is bypassed,
    /// which would answer without laying its lines out in the group.
    pub(crate) group_child_uncached: bool,
    /// Whether a multicol container of plain paragraphs and a height of
    /// `auto` is laid out without keeping its groups for pagination, which
    /// leaves its columns in one tall set that the page walk cuts (see
    /// its `paged_spanning` module in [`crate::layout::multicol`]).
    pub(crate) unpaged_plain_columns: bool,
    /// The multicol containers without a spanner whose columns pagination
    /// filled page by page.
    pub(crate) page_filled_columns: Vec<usize>,
    /// Whether the page walk moved any of those containers away from the
    /// origin in [`Self::page_filled_origins`] that their columns were filled
    /// from, which leaves them in the wrong pages.
    pub(crate) page_filled_columns_moved: bool,
    /// Where an earlier attempt's page walk moved a container whose columns
    /// are filled page by page, which fills them from there.
    pub(crate) page_filled_origins: std::collections::HashMap<usize, f32>,
    /// The header and footer groups of the tables in the flow being paginated
    /// that repeat on each page of their table. Pagination fills it before it
    /// looks for the parts of boxes that a break cannot separate, since a
    /// repeated header goes along with the first body row below it while
    /// the rows of one that does not repeat are rows like any other.
    pub(crate) repeated_table_groups: std::collections::HashSet<usize>,
    /// Accepted owner origins used to replan leading spanners from source layout.
    pub(crate) spanning_page_origins: std::collections::HashMap<usize, f32>,
    /// How far the page walk has moved the columns after each spanner of a
    /// multicol container whose children are boxes, for the breaks inside
    /// the spanner.
    pub(crate) spanner_column_shifts: std::collections::HashMap<usize, f32>,
    /// How far the pages pushed the column content after each spanner of a
    /// multicol container below where it would start, which the spanner may
    /// grow into without moving that content.
    pub(crate) spanner_column_slack: std::collections::HashMap<usize, f32>,
    /// How far an earlier attempt's page walk had to move the columns after
    /// each spanner, for the breaks inside it: the columns are planned that
    /// far below it from the start, so that they break where their pages
    /// end.
    pub(crate) spanner_growth: std::collections::HashMap<usize, f32>,
    /// The spanners whose columns after them were planned page by page
    /// before this page walk, which can plan them below a growth.
    pub(crate) planned_spanners: std::collections::HashSet<usize>,
    /// How far the breaks inside each spanner grew it in this page walk.
    pub(crate) spanner_breaks_growth: std::collections::HashMap<usize, f32>,
    /// How deeply the child layouts of this pass are nested, and whether that
    /// passed its limit.
    pub(crate) recursion: LayoutRecursion,
}

/// The nesting of the child layouts running at a moment (see
/// `compute_child_layout_with_block_ctx` in [`crate::layout::dispatch`]).
///
/// The stack grows on demand while a layout recurses, so a cycle that never
/// ends does not overflow it; it takes memory until the process is gone. Past
/// `limit` nested layouts the pass stops descending and `exceeded_at` names the
/// box it stopped at, which ends the pass with an error.
#[derive(Debug)]
pub(crate) struct LayoutRecursion {
    pub(crate) depth: usize,
    pub(crate) limit: usize,
    pub(crate) exceeded_at: Option<usize>,
    /// The deepest nesting so far, for the tests that size the limit.
    #[cfg(test)]
    pub(crate) peak: usize,
}

impl Default for LayoutRecursion {
    fn default() -> Self {
        Self {
            depth: 0,
            limit: super::MAX_LAYOUT_RECURSION,
            exceeded_at: None,
            #[cfg(test)]
            peak: 0,
        }
    }
}

impl LayoutRecursion {
    /// Count one more nested layout of the box `idx`, or refuse it: `false`
    /// when the limit is passed (now or earlier in this pass), and the layout
    /// must not run. The layout that is let in is left with [`Self::leave`].
    pub(crate) fn enter(&mut self, idx: usize) -> bool {
        if self.exceeded_at.is_some() {
            return false;
        }
        if self.depth >= self.limit {
            self.exceeded_at = Some(idx);
            return false;
        }
        self.depth += 1;
        #[cfg(test)]
        {
            self.peak = self.peak.max(self.depth);
        }
        true
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }
}

/// The `text-group-align` group the lines being laid out belong to: the
/// lines of the block formatting context under the box that declares it
/// (CSS Text 4, group alignment).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum TextGroupScope {
    /// No group reaches the lines being laid out.
    #[default]
    None,
    /// Measuring: the lines laid out report the space they leave unfilled,
    /// and the shortest of it is the group's padding.
    Probing,
    /// Inside a group being measured or skipped, below a box that roots a
    /// group of its own: that group is neither measured nor applied, since
    /// its lines are not part of the outer group, and laying it out once
    /// keeps nested groups linear.
    Skipping,
    /// Laying out for real: every line takes the group's padding.
    Applying {
        align: shodo::style::TextGroupAlign,
        padding: f32,
    },
}

#[derive(Debug)]
pub(crate) struct NodeLayoutState {
    pub(crate) box_key: BoxKey,
    pub(crate) taffy_child_walks: Option<Vec<protocol::NodeId>>,
}

/// The out-of-flow candidates that no box claimed, as the root handed them to
/// the library's positioning pass for the initial containing block.
#[derive(Debug)]
pub(crate) struct RootOofCapture {
    pub(crate) root: protocol::NodeId,
    pub(crate) available_space: Size<protocol::AvailableSpace>,
    pub(crate) candidates: protocol::OofCandidates,
    /// The override checkpoint from before the static-position overrides of the
    /// positioning pass were pushed, while they are in place.
    pub(crate) checkpoint: Option<usize>,
}

pub(crate) struct LayoutSession<'doc> {
    pub(crate) document: &'doc mut Document,
    pub(crate) context: LayoutContext,
    pub(crate) style_views: super::style_views::StyleViews<'doc>,
    pub(crate) scoped_overrides: super::style_views::ScopedOverrides,
}

impl<'doc> LayoutSession<'doc> {
    pub(crate) fn with_cascade(
        document: &'doc mut Document,
        cascade: &'doc raikiri_style::CascadeResult,
    ) -> Self {
        document.layout_cache_context.begin_session();
        document.layout_cache_context.publish_source();
        document.box_style_data.begin_session();
        Self {
            document,
            context: LayoutContext::default(),
            style_views: super::style_views::StyleViews::new(cascade),
            scoped_overrides: Default::default(),
        }
    }

    /// Publish pending document mutations before any parent cache lookup.
    pub(crate) fn sync_layout_cache_mutations(&mut self) {
        self.assert_style_queries_allowed();
        self.publish_layout_cache_mutations();
        self.refresh_style_views();
    }

    pub(crate) fn publish_layout_cache_mutations(&mut self) {
        if self.document.layout_dirty {
            self.scoped_overrides.assert_inactive();
            self.document.layout_cache_context.publish_metadata();
            self.context.grid_layout_info.clear();
            self.context.flex_baseline_lines.clear();
            self.context.taffy_hoisted_children.clear();
            self.context.safe_static_positions.clear();
            self.context.vertical_block_size_seeds.clear();
            self.context.variant_caches.clear();
            self.context.content_limit_measures.clear();
            self.document.layout_dirty = false;
        }
    }

    pub(crate) fn resolved_edge_basis(&self, idx: usize) -> Option<f32> {
        self.context
            .resolved_edge_bases
            .iter()
            .rev()
            .find(|(key, _)| *key == idx)
            .map(|(_, basis)| *basis)
    }

    pub(crate) fn cache_override_changed(&mut self, idx: usize) {
        self.assert_native_style_access_allowed();
        let key = self
            .nodes
            .box_key(idx)
            .expect("cache override has a box key");
        self.document.layout_cache_context.override_changed(key);
    }

    /// [`Self::cache_override_changed`] for a change that leaves the cache
    /// generation alone: only the box `idx` is set apart from its cached sizes.
    pub(crate) fn cache_local_override_changed(&mut self, idx: usize) {
        self.assert_native_style_access_allowed();
        let key = self
            .nodes
            .box_key(idx)
            .expect("cache override has a box key");
        self.document
            .layout_cache_context
            .local_override_changed(key);
    }

    /// Request a horizontal box's first baseline during size-only layout,
    /// restoring the request stack even if measuring a descendant panics.
    pub(crate) fn with_baseline_measure<R>(
        &mut self,
        idx: usize,
        measure: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.nodes[idx].used_writing_mode.is_vertical() {
            return measure(self);
        }
        let depth = self.context.baseline_measure_owners.len();
        self.context.baseline_measure_owners.push(idx);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(self)));
        self.context.baseline_measure_owners.truncate(depth);
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Enclose both Taffy's lookup and its eventual store in the same frame.
    pub(crate) fn with_cache_frame<R>(
        &mut self,
        idx: usize,
        mut view: raikiri_layout_style::ViewContext,
        compute: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.sync_layout_cache_mutations();
        let key = self
            .nodes
            .box_key(idx)
            .expect("cached layout has a box key");
        if let Some((_, basis)) = self
            .context
            .resolved_edge_bases
            .iter()
            .rev()
            .find(|(key, _)| *key == idx)
        {
            view.percent_basis = raikiri_layout_style::PercentBasis::Definite(*basis);
        }
        let frame = self.document.layout_cache_context.enter_view(key, view);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compute(self)));
        self.document.layout_cache_context.leave(frame);
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    pub(crate) fn node_state(&self, key: usize) -> Option<RefMut<'_, NodeLayoutState>> {
        let box_key = self.document.nodes.box_key(key)?;
        let state = self
            .document
            .layout_cache_context
            .node_state(box_key, self.document.layout_dirty);
        debug_assert_eq!(state.box_key, box_key);
        Some(state)
    }
}

impl Drop for LayoutSession<'_> {
    fn drop(&mut self) {
        self.document.layout_cache_context.end_session();
    }
}

impl Deref for LayoutSession<'_> {
    type Target = Document;

    fn deref(&self) -> &Self::Target {
        self.document
    }
}

impl DerefMut for LayoutSession<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.document
    }
}

#[cfg(test)]
mod tests;

/// The flex lines of the items a flex container was asked to record (see
/// `table_items::layout` in [`crate::layout::dispatch`]).
#[derive(Debug, Default)]
pub(crate) struct FlexItemLines {
    /// The room the line of each item gives it, by item.
    pub(crate) aligned: HashMap<usize, LineRoom>,
    /// The same with the lines packed at the start of the container: the
    /// size each line takes from its items, before `align-content` shares
    /// out the free room. Empty when the container shares no room.
    pub(crate) packed: HashMap<usize, LineRoom>,
    /// The room the lines leave free across a container that shares it out
    /// between them with `align-content`; negative when the lines overflow
    /// the container, and zero when it shares no room.
    pub(crate) free_room: f32,
}
