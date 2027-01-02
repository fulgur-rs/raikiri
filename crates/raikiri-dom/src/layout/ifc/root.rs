//! Per-root state of the shodo inline engine: the built paragraph, the lines of
//! the last performed layout, and the document-level engine handles.

use super::boxes::IfcBox;
use super::clear_breaks::ClearBreakIndex;
use super::first_letter::LetterStyle;
use super::positioned_runs::objects::ObjectTextPrefixes;
use super::projection::{BlockIntrinsics, Projected, ProjectedIfc};
use super::text_wrap::TextWrapMap;
use crate::layout::protocol::{CollapsibleMarginSet, OofCandidates};
use raikiri_style::ComputedTextIndent;
use shodo::font::FontCollection;
use shodo::geometry::WritingMode;
use shodo::limits::Limits;
use shodo::style::LineOptions;
use shodo::{LayoutContext, Line, Paragraph};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, OnceLock};

/// How many paragraphs resolved for earlier percentage bases a root keeps.
const MAX_EDGE_PARAGRAPHS: usize = 3;

/// Optional paragraph content and column placements. Plain text paragraphs
/// read the shared empty state until a column layout places their lines.
#[derive(Clone, Default)]
pub(crate) struct IfcExtras {
    /// Children laid out as boxes of their own (floats and atomic inlines),
    /// in document order.
    pub(crate) boxes: Vec<IfcBox>,
    /// Fixed-size images of `::before` and `::after` content, independent of
    /// the DOM box arena.
    pub(crate) generated_atomics: Vec<(shodo::node::NodeId, shodo::AtomicSize)>,
    /// Block-level `::before` and `::after` boxes of the paragraph, which the
    /// line loop places between the lines at their tokens.
    pub(crate) generated_blocks: Arc<[super::generated_blocks::GeneratedBlock]>,
    /// The paragraphs the intrinsic widths are measured from when the content
    /// of [`Self::generated_blocks`] is measured apart.
    pub(crate) block_intrinsics: Option<Arc<BlockIntrinsics<Paragraph>>>,
    /// Atomic `::before` and `::after` boxes without content, sized against
    /// the paragraph's width when it is laid out.
    pub(crate) generated_boxes: Arc<[super::generated_atomics::GeneratedAtomic]>,
    /// Paint offsets of the relatively positioned inline elements of the
    /// paragraph, by DOM node id.
    pub(crate) offsets: Vec<(usize, (f32, f32))>,
    /// The insets of the elements in `offsets` whose offset depends on the
    /// root's size or writing mode, by index in `offsets`, which
    /// [`IfcRoot::resolve_percent_offsets`] applies.
    pub(crate) percent_insets: Vec<(usize, super::style::InlineRelativeInsets)>,
    /// The text nodes after the root in the anonymous flex or grid item it
    /// starts, which the paragraph holds too.
    pub(crate) run_tail: Vec<usize>,
    /// Line ranges of the last performed lines and where each range is drawn
    /// in the columns of a multicol container, when the lines are split
    /// across columns. `y` is the block offset the range's first line is
    /// drawn at.
    pub(crate) multicol_fragments: Option<Vec<crate::node::MulticolTextFragment>>,
    /// For each piece of the root's box broken between its lines at the
    /// column ends, in order, how far it runs down its column and how far its
    /// box begins above that: the pieces stitched together make the whole box
    /// a sliced box paints (CSS Fragmentation 3, 5.4). An entry left `None`
    /// was not placed with its lines.
    pub(crate) multicol_piece_extents: Vec<Option<(f32, f32)>>,
    pub(crate) letter_styles: Vec<super::first_letter::LetterStyle>,
}

// Converting even an empty vector to an Arc allocates its reference counts.
// Use the shared empty slice when a paragraph has no generated boxes.
fn shared_slice<T>(items: Vec<T>) -> Arc<[T]> {
    if items.is_empty() {
        Arc::default()
    } else {
        items.into()
    }
}

impl IfcExtras {
    fn has_content(&self) -> bool {
        !self.boxes.is_empty()
            || !self.generated_atomics.is_empty()
            || !self.generated_blocks.is_empty()
            || self.block_intrinsics.is_some()
            || !self.generated_boxes.is_empty()
            || !self.offsets.is_empty()
            || !self.percent_insets.is_empty()
            || !self.run_tail.is_empty()
            || !self.letter_styles.is_empty()
    }

    fn without_columns(&self) -> Option<Box<Self>> {
        self.has_content().then(|| {
            Box::new(Self {
                boxes: self.boxes.clone(),
                generated_atomics: self.generated_atomics.clone(),
                generated_blocks: self.generated_blocks.clone(),
                block_intrinsics: self.block_intrinsics.clone(),
                generated_boxes: self.generated_boxes.clone(),
                offsets: self.offsets.clone(),
                percent_insets: self.percent_insets.clone(),
                run_tail: self.run_tail.clone(),
                multicol_fragments: None,
                multicol_piece_extents: Vec::new(),
                letter_styles: self.letter_styles.clone(),
            })
        })
    }
}

impl std::ops::Deref for IfcRoot {
    type Target = IfcExtras;

    fn deref(&self) -> &IfcExtras {
        static EMPTY: std::sync::LazyLock<IfcExtras> = std::sync::LazyLock::new(IfcExtras::default);
        match &self.extras {
            Some(extras) => extras,
            None => &EMPTY,
        }
    }
}

impl std::ops::DerefMut for IfcRoot {
    fn deref_mut(&mut self) -> &mut IfcExtras {
        self.extras.get_or_insert_default()
    }
}

/// A block laid out as one shodo paragraph.
#[derive(Clone)]
pub(crate) struct IfcRoot {
    extras: Option<Box<IfcExtras>>,
    pub(crate) ruby_containers: Arc<super::ruby::RubyContainers>,
    /// `Paragraph` is a cheap clone over shared data, so it is held directly.
    ///
    /// Percentage margins and padding of its inline boxes are resolved
    /// against zero, as intrinsic sizing requires (CSS Sizing 3 §5.2.1).
    pub(crate) paragraph: Paragraph,
    /// The paragraph the lines are broken from: [`Self::paragraph`] with its
    /// percentage margins and padding resolved against [`Self::edge_basis`].
    /// The same paragraph when it has none.
    pub(crate) line_paragraph: Paragraph,
    /// The containing block inline size [`Self::line_paragraph`] was
    /// resolved for, set by [`Self::resolve_percent_edges`].
    pub(crate) edge_basis: f32,
    /// Paragraphs resolved for earlier nonzero bases, most recent first. A
    /// parent that probes a few widths before the final layout comes back
    /// to them without shaping the paragraph again.
    edge_paragraphs: Vec<(f32, Paragraph)>,
    /// Writing mode used to shape the paragraph.
    pub(crate) writing_mode: WritingMode,
    pub(crate) options: LineOptions,
    pub(crate) indent: ComputedTextIndent,
    // The paragraph and its original line options determine these without
    // a containing width. Only used when no child box contributes a size.
    // A warning from the first scan disables reuse for this paragraph.
    pub(crate) text_intrinsics: OnceLock<Option<(f32, f32)>>,
    /// Lines of the last performed layout, if any.
    pub(crate) lines: Option<IfcLines>,
    /// Fixed-size image marker independent of the DOM box arena.
    pub(crate) marker_atomic: Option<(shodo::node::NodeId, shodo::AtomicSize)>,
    /// The outside image marker contributes leading before the first baseline.
    pub(crate) outside_marker_height: Option<f32>,
    /// The root's `direction` is `rtl`: its lines start at the right edge.
    pub(crate) rtl: bool,
    /// The rendered legend of a fieldset root, the first of its boxes, which
    /// the line loop lays out over the block-start border of the root (see
    /// [`super::projection::paragraph_legend`]).
    pub(crate) legend: Option<usize>,
    /// First entry of each owner in `offsets`. Keys and order remain fixed
    /// for this paragraph; percentage resolution only updates the values.
    offset_index: Option<Arc<HashMap<usize, usize>>>,
    /// The root's content height when it is definite, which a percentage
    /// `top` or `bottom` of its inline elements refers to.
    pub(crate) definite_height: Option<f32>,
    /// The root's physical content width, which a percentage `left` or
    /// `right` of its inline elements refers to. Lines may be narrower when
    /// the root lays them out in columns.
    pub(crate) containing_width: Option<f32>,
    /// A vertical root's physical content width, its block extent, which a
    /// percentage width of its empty atomic `::before` and `::after` boxes
    /// refers to when its lines are broken again.
    pub(crate) vertical_width: Option<f32>,
    /// `<br>` elements with a physical `clear`: the line after each starts
    /// below the floats it clears.
    pub(crate) cleared_breaks: ClearBreakIndex,
    /// The root is a fixed box: its containing block is the page area.
    pub(crate) fixed: bool,
    /// The last baseline of the last performed layout, from the content-box
    /// top, when the root laid out its lines in columns of its own: that of
    /// its last group of columns or spanner with one, which
    /// `multicol_fragments` alone cannot tell, since the spanners are not
    /// among them.
    pub(crate) columns_last_baseline: Option<Option<f32>>,
    /// Raw root fragments already own the physical origin of each line range.
    pub(crate) multicol_fragment_origins_recorded: bool,
    /// Each of `multicol_fragments` holds in `x` and `y` the physical offset
    /// its lines are drawn at from where the box lays them out, as a vertical
    /// multicol container records them.
    pub(crate) multicol_fragment_physical_offsets: bool,
    /// The lines end in an ellipsis where they overflow the root
    /// (`text-overflow: ellipsis`).
    pub(crate) ellipsis: bool,
    /// The root's `line-clamp` (CSS Overflow 4 §4.1): the lines past the
    /// clamp point are dropped, and the last kept line can end in a block
    /// ellipsis.
    pub(crate) line_clamp: raikiri_style::property::LineClamp,
    /// The root's text does not wrap (`text-wrap-mode: nowrap`).
    pub(crate) nowrap: bool,
    /// Whether each text source (a DOM text node or a generated
    /// pseudo-element), atomic inline or inline box of the paragraph sits in
    /// content that does not wrap, by node id.
    pub(crate) text_nowrap: TextWrapMap,
    /// The opacity of the translucent `::first-line` boxes around the first
    /// line, multiplied.
    pub(crate) first_line_opacity: Option<f32>,
    /// The values the paragraph's text and inline elements have on its first
    /// line.
    first_line_styles: Arc<super::first_line::FirstLineStyles>,
    letter_style_index: Arc<LetterStyleIndex>,
}

#[derive(Default)]
struct LetterStyleIndex {
    fragments: HashMap<(usize, Option<usize>, Option<usize>), usize>,
    owners: HashMap<(usize, usize), usize>,
    parents: HashMap<usize, usize>,
    dom_sources: HashMap<usize, Vec<usize>>,
    generated_sources: HashMap<usize, usize>,
}

impl LetterStyleIndex {
    /// The index of `styles`. Every paragraph without a first letter shares
    /// the one empty index.
    fn shared(styles: &[LetterStyle]) -> Arc<Self> {
        static EMPTY: std::sync::OnceLock<Arc<LetterStyleIndex>> = std::sync::OnceLock::new();
        if styles.is_empty() {
            EMPTY.get_or_init(Arc::default).clone()
        } else {
            Arc::new(Self::new(styles))
        }
    }

    fn new(styles: &[LetterStyle]) -> Self {
        let mut index = Self::default();
        for (position, style) in styles.iter().enumerate() {
            for owner in [Some(style.source_owner), None] {
                index
                    .fragments
                    .entry((style.box_id, style.source_container, owner))
                    .or_insert(position);
            }
            index
                .owners
                .entry((style.box_id, style.source_owner))
                .or_insert(position);
            index.parents.entry(style.box_id).or_insert(position);
            if style.source_range.is_some() {
                index
                    .dom_sources
                    .entry(style.source_owner)
                    .or_default()
                    .push(position);
            }
            // Generated runs use the last matching retained style; the other
            // public accessors preserve the first matching projection entry.
            index.generated_sources.insert(style.box_id, position);
        }
        index
    }
}

/// Where the line layout of a paragraph put one of its block children, in
/// block offsets from the content-box block-start edge, before any relative
/// offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlockBox {
    pub(crate) node: usize,
    /// The start of the border box.
    pub(crate) top: f32,
    /// The end of the border box.
    pub(crate) bottom: f32,
    /// Where the margins after the block end, before what follows them.
    pub(crate) end: f32,
    pub(crate) first_baseline: Option<f32>,
    /// Its last baseline, measured like `first_baseline`.
    pub(crate) last_baseline: Option<f32>,
    /// Where the content before it ends, above the margins that collapse
    /// with its top margin.
    pub(crate) start: f32,
}

/// Placement records needed only by paragraphs with boxes, floats or
/// fragmentation. Plain lines share the empty state.
#[derive(Clone, Default)]
pub(crate) struct IfcLinesExtras {
    /// Out-of-flow candidates bubbled from in-flow child layouts.
    pub(crate) oof_candidates: OofCandidates,
    /// Each block child of the root with the index of the first line after
    /// it.
    pub(crate) block_line_starts: Vec<(usize, usize)>,
    /// Each block-level `::before` and `::after` of the root, in document
    /// order, with the number of block children laid out before it and the
    /// index of its first line. A fragmenting layout records none.
    pub(crate) generated_block_starts: Vec<(usize, usize)>,
    /// The lines of each block-level `::before` and `::after` laid out in
    /// the paragraph, as the index of its first line and of the first line
    /// after it, a block split between fragmentainers once in each.
    pub(crate) generated_block_lines: Vec<(usize, usize)>,
    /// Each block child and each block-level `::before` and `::after` laid
    /// out in the paragraph, in document order: the index of its first line
    /// (the first line after it for a block child), of the first line after
    /// it, and the block offset where it starts, as
    /// [`IfcLines::first_block_start`] gives it for the first. The root's own
    /// `::before`, which comes before every box, is left out. A fragmenting
    /// layout records none.
    pub(crate) block_starts: Vec<(usize, usize, f32)>,
    /// Each block child of the root with the index of the first line after it
    /// and the block offset, from the content-box block-start edge, where the
    /// content after it starts: below its border box and the margins that
    /// follow it. A fragmenting layout records none.
    pub(crate) block_ends: Vec<(usize, usize, f32)>,
    /// Each block child of the root laid out with the lines, in document
    /// order.
    pub(crate) block_boxes: Vec<BlockBox>,
    /// Accepted float placements recorded by a fragmenting IFC layout.
    pub(crate) fragment_box_placements: Vec<IfcBoxFragment>,
    /// Line ranges already assigned to fragmentainers by a fragmenting IFC layout.
    pub(crate) fragmentainer_line_ranges: Option<Vec<crate::node::MulticolTextFragment>>,
    /// The block-level `::before` and `::after` boxes the lines were laid
    /// out in, in document order. A fragmenting layout records none.
    pub(crate) placed_blocks: Vec<super::generated_blocks::PlacedBlock>,
    /// The forced page breaks the generated blocks ask for, in the order their
    /// end tokens were met. A fragmenting layout records none.
    pub(crate) forced_breaks: Vec<super::generated_blocks::ForcedBreak>,
    /// The floats beside the lines of a horizontal paragraph laid out in one
    /// piece, when there are any: the room of a line that holds nothing but
    /// out-of-flow boxes, which is not among the lines, is asked of them.
    pub(crate) line_floats: Option<std::sync::Arc<super::flow::LineFloats>>,
}

impl IfcLinesExtras {
    pub(super) fn into_storage(self) -> Option<Box<Self>> {
        // Even an empty set of committed ranges marks a fragmented layout.
        let empty = self.fragmentainer_line_ranges.is_none()
            && self.line_floats.is_none()
            && self.oof_candidates.is_empty()
            && self.block_line_starts.is_empty()
            && self.generated_block_starts.is_empty()
            && self.generated_block_lines.is_empty()
            && self.block_starts.is_empty()
            && self.block_ends.is_empty()
            && self.block_boxes.is_empty()
            && self.fragment_box_placements.is_empty()
            && self.placed_blocks.is_empty()
            && self.forced_breaks.is_empty();
        (!empty).then(|| Box::new(self))
    }
}

impl std::ops::Deref for IfcLines {
    type Target = IfcLinesExtras;

    fn deref(&self) -> &IfcLinesExtras {
        static EMPTY: std::sync::LazyLock<IfcLinesExtras> =
            std::sync::LazyLock::new(IfcLinesExtras::default);
        match &self.extras {
            Some(extras) => extras,
            None => &EMPTY,
        }
    }
}

impl std::ops::DerefMut for IfcLines {
    fn deref_mut(&mut self) -> &mut IfcLinesExtras {
        self.extras.get_or_insert_default()
    }
}

/// Lines broken for one content-box width.
#[derive(Clone)]
pub(crate) struct IfcLines {
    pub(super) extras: Option<Box<IfcLinesExtras>>,
    /// Content-box width the lines were broken at.
    pub(crate) width: f32,
    /// Shared, so cloning a root or a document does not copy them.
    pub(crate) lines: Arc<Vec<Line>>,
    /// Lazily prepared bidi states for these retained text datasets. Warm
    /// clones share the states; cold clones initialize independently.
    pub(crate) object_text_prefixes: OnceLock<Arc<ObjectTextPrefixes>>,
    /// Sum of the line advances.
    pub(crate) height: f32,
    /// True when some line was laid out beside a float (its space was
    /// narrower than the content box or did not start at the content start).
    pub(crate) beside_floats: bool,
    /// True when floats from outside the paragraph moved some line down
    /// below them, to where it fits the room they leave.
    pub(crate) below_floats: bool,
    /// Empty content-start space below inherited floats, with no owned
    /// content above their exclusion end. Pagination may consume it once.
    pub(crate) external_float_gap: f32,
    /// Space already consumed when the paragraph moved whole to a new page.
    pub(crate) discarded_float_gap: f32,
    /// Bottom margins of a last block child that collapse through the root's
    /// bottom edge with the root's own (CSS 2.1 8.3.1); not in `height`.
    pub(crate) escaping_margin: CollapsibleMarginSet,
    /// Collapsed top margins of a block child that starts the paragraph, with
    /// no line or separating block above it (CSS 2.1 8.3.1). Eligible roots
    /// return them to the parent instead of placing them inside their content
    /// box. `None` when the paragraph starts otherwise.
    pub(crate) leading_block_margin: Option<CollapsibleMarginSet>,
    /// The first baseline of the first block child laid out before any line
    /// that has one, measured like the lines' block offsets. The root takes
    /// it as its own first baseline, as a block container takes that of its
    /// first child with one (CSS Box Alignment 3 §9.1). `None` when a line comes
    /// first or no such block exists.
    pub(crate) leading_block_baseline: Option<f32>,
    /// Where the first block child or the root's own block-level `::after`
    /// starts: the index of the first line after it and the block offset,
    /// from the content-box block-start edge, below the lines and the
    /// margins above it that do not escape through the root's top edge,
    /// before its own margins. `None` when the root has neither, or when a
    /// block-level `::before` or `::after` of a descendant comes before it.
    /// A fragmenting layout records none.
    pub(crate) first_block_start: Option<(usize, f32)>,
    /// The block offset, from the content-box block-start edge, where the
    /// content of the paragraph ends: below its last line or block and the
    /// margins after them, as an empty block after the content would start.
    pub(crate) flow_end: f32,
    /// The maximum content height `line-clamp: auto` clamped these lines
    /// at, kept so that breaking them again for another width clamps at the
    /// same height.
    pub(crate) clamp_height_cap: Option<f32>,
    /// Block offsets added to the lines by pagination: `(first line, delta)`
    /// moves that line and every later one down by `delta`, when a box of the
    /// paragraph was moved to a later page.
    pub(crate) shifts: LineShifts,
    /// Column whose final line range overflowed the fragmentainer budget.
    pub(crate) unfragmented_tail_column: Option<usize>,
}

/// Placement of an IFC-owned box accepted in one fragmentainer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct IfcBoxFragment {
    pub(crate) node_id: usize,
    pub(crate) fragmentainer: usize,
    pub(crate) rect: crate::fragment::FragmentRect,
}

/// Block offsets added to the lines of a paragraph by pagination, as
/// `(first line, delta)` entries in the order they were added.
///
/// The running totals of the deltas answer the shift of one line with a
/// binary search while the entries are in line order, which is how
/// pagination adds them; otherwise the entries are summed directly. Both
/// add the same deltas in the same order, so the results are identical.
#[derive(Clone, Debug)]
pub(crate) struct LineShifts {
    entries: Vec<(usize, f32)>,
    /// `totals[k]` is the sum of the first `k` deltas.
    totals: Vec<f32>,
    /// Some entry starts at an earlier line than the one before it.
    unordered: bool,
    /// How far `align-content` moved all of the content down, before
    /// pagination moved any of it. Not an entry: the content was laid out
    /// there, and no page or column moved it.
    aligned: f32,
}

impl Default for LineShifts {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            totals: vec![std::iter::empty::<f32>().sum()],
            unordered: false,
            aligned: 0.0,
        }
    }
}

impl LineShifts {
    /// Move every line down by `offset`, the content alignment of the
    /// paragraph box.
    pub(crate) fn align(&mut self, offset: f32) {
        self.aligned = offset;
    }

    /// How far the content alignment of the paragraph box moved every line.
    pub(crate) fn aligned(&self) -> f32 {
        self.aligned
    }

    /// Move line `first` and every later line down by `delta`.
    pub(crate) fn push(&mut self, first: usize, delta: f32) {
        self.unordered |= self.entries.last().is_some_and(|&(last, _)| last > first);
        self.entries.push((first, delta));
        let total = self.totals[self.totals.len() - 1] + delta;
        self.totals.push(total);
    }

    /// The entries in the order they were added.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &(usize, f32)> {
        self.entries.iter()
    }

    /// Whether no entry moves any line.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The sum of every delta.
    pub(crate) fn total(&self) -> f32 {
        self.totals[self.totals.len() - 1]
    }

    /// How far the entries, and the content alignment, move line `index`
    /// down.
    pub(crate) fn of(&self, index: usize) -> f32 {
        let moved = if self.unordered {
            self.entries
                .iter()
                .filter(|(first, _)| *first <= index)
                .map(|(_, delta)| delta)
                .sum()
        } else {
            self.totals[self.entries.partition_point(|&(first, _)| first <= index)]
        };
        // Adding nothing keeps the sign of a zero sum.
        if self.aligned == 0.0 {
            moved
        } else {
            moved + self.aligned
        }
    }
}

impl IntoIterator for LineShifts {
    type Item = (usize, f32);
    type IntoIter = std::vec::IntoIter<(usize, f32)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl IfcLines {
    pub(super) fn append_candidates(&mut self, candidates: &mut OofCandidates) {
        if !candidates.is_empty() {
            self.oof_candidates.append(candidates);
        }
    }

    /// How far pagination and the content alignment moved line `index` down.
    pub(crate) fn shift_of(&self, index: usize) -> f32 {
        self.shifts.of(index)
    }

    /// The block offset of the end of the paragraph's content from its
    /// content-box top: its laid-out height, moved as the content after its
    /// last line was. A block child after the last line records its shift
    /// at the line index one past the end, so that shift, including a
    /// block-end margin truncated at a break, moves the end too.
    pub(crate) fn shifted_height(&self) -> f32 {
        self.height + self.shift_of(self.lines.len())
    }

    /// The block offset of line `index` from the content-box top, with the
    /// pagination shift.
    pub(crate) fn line_top(&self, index: usize) -> f32 {
        self.lines
            .get(index)
            .map_or(0.0, |line| line.block_offset())
            + self.shift_of(index)
    }
}

impl IfcRoot {
    /// Whether the paragraph holds no box but atomic inlines and out-of-flow
    /// boxes, and no generated blocks: its boxes all sit on its lines, so the
    /// lines can be split between columns with the boxes on them.
    pub(crate) fn holds_only_line_boxes(&self) -> bool {
        use super::boxes::IfcBoxKind;
        self.generated_blocks.is_empty()
            && self
                .boxes
                .iter()
                .all(|box_| matches!(box_.kind, IfcBoxKind::Atomic | IfcBoxKind::OutOfFlow))
    }

    /// Baseline of the last line of the last performed layout, from the
    /// content-box top: of the lowest last line of the columns its lines
    /// went in, if they did, as in Chromium.
    pub(crate) fn last_baseline(&self) -> Option<f32> {
        if let Some(baseline) = self.columns_last_baseline {
            return baseline;
        }
        let lines = self.lines.as_ref()?;
        match self.multicol_fragments.as_deref() {
            Some(columns) if !columns.is_empty() => {
                crate::layout::multicol::paragraph_spanners::columns_last_baseline(lines, columns)
                    .map(|baseline| baseline + lines.shifts.aligned())
            }
            _ => super::flow::last_baseline(lines),
        }
    }

    /// Whether `line` cannot wrap: its text and atomic inlines all sit in
    /// `text-wrap-mode: nowrap` content. A line with neither, such as one
    /// holding only an empty padded inline, is decided by its inline boxes,
    /// and a line with no recorded content by the root.
    pub(crate) fn line_is_nowrap(&self, line: &shodo::Line) -> bool {
        let content = |fragment: shodo::Fragment<'_>| match fragment {
            shodo::Fragment::GlyphRun(run) => run.node().map(|node| node.0),
            shodo::Fragment::Atomic(atomic) => Some(atomic.node.0),
            _ => None,
        };
        let inline_box = |fragment: shodo::Fragment<'_>| match fragment {
            shodo::Fragment::InlineBox(inline) => Some(inline.node.0),
            _ => None,
        };
        self.nodes_are_nowrap(line, content)
            .or_else(|| self.nodes_are_nowrap(line, inline_box))
            .unwrap_or(self.nowrap)
    }

    /// Whether every recorded node `pick` takes from `line`'s fragments does
    /// not wrap; `None` when it takes no recorded node.
    fn nodes_are_nowrap(
        &self,
        line: &shodo::Line,
        pick: impl Fn(shodo::Fragment<'_>) -> Option<u64>,
    ) -> Option<bool> {
        let mut any = false;
        for fragment in line.fragments() {
            let Some(nowrap) = pick(fragment).and_then(|node| self.text_nowrap.get(node)) else {
                continue;
            };
            if !nowrap {
                return Some(false);
            }
            any = true;
        }
        any.then_some(true)
    }

    pub(crate) fn new(projected: ProjectedIfc) -> Self {
        let Projected {
            paragraph,
            meta,
            block_intrinsics,
            floated_letter: _,
        } = projected;
        let letter_style_index = LetterStyleIndex::shared(&meta.letter_styles);
        let offset_index = (!meta.offsets.is_empty()).then(|| {
            let mut index = HashMap::with_capacity(meta.offsets.len());
            for (entry, &(owner, _)) in meta.offsets.iter().enumerate() {
                #[cfg(test)]
                super::positioned_runs::tests::offset_tests::note_index_entry();
                index.entry(owner).or_insert(entry);
            }
            Arc::new(index)
        });
        let extras = IfcExtras {
            boxes: meta.boxes,
            generated_atomics: meta.generated_atomics,
            generated_blocks: shared_slice(meta.generated_blocks),
            block_intrinsics: block_intrinsics.map(Arc::from),
            generated_boxes: shared_slice(meta.generated_boxes),
            offsets: meta.offsets,
            percent_insets: meta.percent_insets,
            run_tail: meta.run_tail,
            multicol_fragments: None,
            multicol_piece_extents: Vec::new(),
            letter_styles: meta.letter_styles,
        };
        Self {
            extras: extras.has_content().then(|| Box::new(extras)),
            ruby_containers: meta.ruby_containers,
            line_paragraph: paragraph.clone(),
            paragraph,
            edge_basis: 0.0,
            edge_paragraphs: Vec::new(),
            writing_mode: meta.writing_mode,
            options: meta.options,
            indent: meta.indent,
            text_intrinsics: OnceLock::new(),
            lines: None,
            marker_atomic: meta.marker_atomic,
            outside_marker_height: meta.outside_marker_height,
            rtl: meta.rtl,
            legend: None,
            offset_index,
            definite_height: None,
            containing_width: None,
            vertical_width: None,
            cleared_breaks: meta.cleared_breaks.into_iter().collect(),
            fixed: meta.fixed,
            columns_last_baseline: None,
            multicol_fragment_origins_recorded: false,
            multicol_fragment_physical_offsets: false,
            ellipsis: meta.ellipsis,
            line_clamp: meta.line_clamp,
            nowrap: meta.nowrap,
            text_nowrap: meta.text_nowrap,
            first_line_opacity: meta.first_line_opacity,
            first_line_styles: meta.first_line_styles,
            letter_style_index,
        }
    }

    /// Clearing a trial placement must not allocate state for a plain paragraph.
    pub(crate) fn set_column_placement(
        &mut self,
        fragments: Option<Vec<crate::node::MulticolTextFragment>>,
        extents: Vec<Option<(f32, f32)>>,
    ) {
        if fragments.is_none()
            && extents.is_empty()
            && self
                .extras
                .as_ref()
                .is_none_or(|extras| !extras.has_content())
        {
            self.extras = None;
            return;
        }
        self.multicol_fragments = fragments;
        self.multicol_piece_extents = extents;
    }

    /// Read the current relative offset without scanning the paragraph's owners.
    pub(crate) fn relative_offset(&self, owner: usize) -> Option<(f32, f32)> {
        #[cfg(test)]
        super::positioned_runs::tests::offset_tests::note_probe();
        let index = *self.offset_index.as_ref()?.get(&owner)?;
        Some(self.offsets[index].1)
    }

    /// Resolve the offsets that depend on the root's size against a content
    /// box [`Self::containing_width`] (else `width`) wide and
    /// [`Self::definite_height`] high, the containing block of its inline
    /// elements.
    pub(crate) fn resolve_percent_offsets(&mut self, width: f32) {
        let width = self.containing_width.unwrap_or(width);
        let Some(extras) = &mut self.extras else {
            return;
        };
        for (index, insets) in &extras.percent_insets {
            extras.offsets[*index].1 =
                insets.offset_in(width, self.definite_height, self.writing_mode, self.rtl);
        }
    }

    /// Resolve the percentage margins and padding of the inline boxes against
    /// `basis`, the inline size of the containing block the lines are laid
    /// out in, for [`Self::line_paragraph`]. The paragraph is rebuilt only
    /// when it has such edges and the basis is neither the current one nor
    /// one of the last few.
    pub(crate) fn resolve_percent_edges(
        &mut self,
        basis: f32,
        cx: &mut LayoutContext,
        fonts: &FontCollection,
    ) {
        if !self.paragraph.has_percent_edges() {
            return;
        }
        // The engine takes a non-finite or negative basis as zero.
        let basis = if basis.is_finite() && basis > 0.0 {
            basis
        } else {
            0.0
        };
        if basis.to_bits() == self.edge_basis.to_bits() {
            return;
        }
        let cached = self
            .edge_paragraphs
            .iter()
            .position(|(cached, _)| cached.to_bits() == basis.to_bits());
        let paragraph = match cached {
            Some(index) => self.edge_paragraphs.remove(index).1,
            None if basis == 0.0 => self.paragraph.clone(),
            // A rebuild over the resource limits keeps the percentages at
            // zero: the lines still lay out, only without those edges. The
            // basis is recorded either way, so the rebuild is not retried
            // for every layout at this width.
            None => self
                .paragraph
                .with_edge_basis(basis, cx, fonts)
                .unwrap_or_else(|_| self.paragraph.clone()),
        };
        let previous = std::mem::replace(&mut self.line_paragraph, paragraph);
        // The base paragraph is at hand for a zero basis.
        if self.edge_basis != 0.0 {
            self.edge_paragraphs.insert(0, (self.edge_basis, previous));
            self.edge_paragraphs.truncate(MAX_EDGE_PARAGRAPHS);
        }
        self.edge_basis = basis;
    }

    /// A copy without the stored lines, for measuring with lines of its own.
    pub(crate) fn without_lines(&self) -> Self {
        Self {
            extras: self.extras.as_deref().and_then(IfcExtras::without_columns),
            ruby_containers: self.ruby_containers.clone(),
            paragraph: self.paragraph.clone(),
            line_paragraph: self.line_paragraph.clone(),
            edge_basis: self.edge_basis,
            // The copy lays out at the basis already resolved; only the
            // stored root resolves again.
            edge_paragraphs: Vec::new(),
            writing_mode: self.writing_mode,
            options: self.options,
            indent: self.indent,
            text_intrinsics: OnceLock::new(),
            lines: None,
            marker_atomic: self.marker_atomic,
            outside_marker_height: self.outside_marker_height,
            rtl: self.rtl,
            legend: self.legend,
            offset_index: self.offset_index.clone(),
            definite_height: self.definite_height,
            containing_width: self.containing_width,
            vertical_width: self.vertical_width,
            cleared_breaks: self.cleared_breaks.clone(),
            fixed: self.fixed,
            columns_last_baseline: None,
            multicol_fragment_origins_recorded: false,
            multicol_fragment_physical_offsets: false,
            ellipsis: self.ellipsis,
            line_clamp: self.line_clamp,
            nowrap: self.nowrap,
            text_nowrap: self.text_nowrap.clone(),
            first_line_opacity: self.first_line_opacity,
            first_line_styles: self.first_line_styles.clone(),
            letter_style_index: self.letter_style_index.clone(),
        }
    }

    /// The values text has on the first line when it sits directly in the
    /// element or generated box `owner`, if a `::first-line` style reaches
    /// the paragraph.
    pub(crate) fn first_line_text_style(
        &self,
        owner: usize,
    ) -> Option<&raikiri_style::ComputedValues> {
        self.first_line_styles.text(owner)
    }

    /// The values the inline element or generated box `id` has on the first
    /// line, if a `::first-line` style reaches the paragraph.
    pub(crate) fn first_line_element_style(
        &self,
        id: usize,
    ) -> Option<&raikiri_style::ComputedValues> {
        self.first_line_styles.element(id)
    }

    /// The `::first-line` boxes with a text decoration whose decorations reach
    /// the first formatted line, outermost first.
    pub(crate) fn first_line_decorating(&self) -> &[(usize, raikiri_style::ComputedValues)] {
        self.first_line_styles.decorating()
    }

    /// The `::first-line` box whose background covers the first formatted
    /// line, with the block it belongs to.
    pub(crate) fn first_line_background(&self) -> Option<&(usize, raikiri_style::ComputedValues)> {
        self.first_line_styles.background()
    }

    /// The inline-start and inline-end margins of the inline element or
    /// generated box `id` on the first line, as the lines are laid out.
    pub(crate) fn first_line_margins(&self, id: usize) -> (f32, f32) {
        // A paragraph that could not be rebuilt for its basis keeps its
        // percentages at zero.
        self.first_line_styles
            .margins(id, self.line_paragraph.edge_basis())
    }

    pub(crate) fn typographic_fragment(
        &self,
        box_id: usize,
        container: Option<usize>,
        owner: Option<usize>,
    ) -> Option<&LetterStyle> {
        self.letter_style_index
            .fragments
            .get(&(box_id, container, owner))
            .and_then(|index| self.letter_styles.get(*index))
    }

    pub(crate) fn typographic_owner(&self, box_id: usize, owner: usize) -> Option<&LetterStyle> {
        self.letter_style_index
            .owners
            .get(&(box_id, owner))
            .and_then(|index| self.letter_styles.get(*index))
    }

    pub(crate) fn typographic_parent(&self, box_id: usize) -> Option<usize> {
        self.letter_style_index
            .parents
            .get(&box_id)
            .and_then(|index| self.letter_styles[*index].parent_box)
    }

    pub(crate) fn typographic_source(
        &self,
        source: shodo::node::TextSource,
    ) -> Option<&LetterStyle> {
        match source {
            shodo::node::TextSource::Dom { node, offset } => self
                .letter_style_index
                .dom_sources
                .get(&(node.0 as usize))?
                .iter()
                .rev()
                .map(|index| &self.letter_styles[*index])
                .find(|style| {
                    style
                        .source_range
                        .as_ref()
                        .is_some_and(|range| range.contains(&offset))
                }),
            shodo::node::TextSource::Generated { node } => self
                .letter_style_index
                .generated_sources
                .get(&(node.0 as usize))
                .and_then(|index| self.letter_styles.get(*index)),
        }
    }
}

/// Run `f` with the engine state taken out of the document, then put it back.
///
/// Never hold the state across a call that lays out another node: that node
/// may be an ifc root that needs the state itself. Returns `None` when the
/// document did not opt in.
pub(crate) fn with_state<R>(
    doc: &mut crate::Document,
    f: impl FnOnce(&mut IfcState) -> R,
) -> Option<R> {
    let mut state = doc.ifc.take()?;
    let result = f(&mut state);
    doc.ifc = Some(state);
    Some(result)
}

/// Document-level engine handles, present once the document has fonts.
pub(crate) struct IfcState {
    pub(crate) fonts: FontCollection,
    // The snapshot from before shaping the roots currently on the nodes.
    // Cloning a document copies those roots, replacing its engine does not.
    pub(super) assigned_fonts: Option<ParagraphFonts>,
    pub(crate) limits: Limits,
    pub(crate) layout_cx: LayoutContext,
    /// Results produced by `Document::shape_standalone_text` for this
    /// document. Atomic because shaping takes `&Document`.
    pub(crate) standalone_calls: AtomicUsize,
    /// The runs [`crate::Document::shape_standalone_text_shared`] handed out
    /// lately.
    pub(crate) standalone_memo: super::standalone::StandaloneMemo,
    /// How many times a paragraph was scanned for its min- and max-content
    /// widths.
    #[cfg(test)]
    pub(crate) intrinsic_measurements: usize,
    /// How many times a paragraph was measured past its widths, which breaks
    /// it into lines.
    #[cfg(test)]
    pub(crate) line_measurements: usize,
    /// Paragraphs are built on several threads when there are at least this
    /// many roots and `parallel_build` is set.
    pub(crate) parallel_threshold: usize,
    /// Whether many roots may be built on several threads. Either way gives
    /// the same paragraphs, also over the installed fonts: shodo picks a
    /// fallback face from the platform catalog in a fixed order, not from the
    /// order in which faces were first loaded. On by default.
    pub(crate) parallel_build: bool,
    /// How the roots of the last layout pass were built.
    pub(crate) last_build: Option<IfcBuildMode>,
    /// Width of the page area of the current layout pass: the containing
    /// block of fixed boxes.
    pub(crate) page_width: Option<f32>,
    /// Whether layout passes keep the paragraphs they build, for later passes
    /// over the same document and cascade to reuse.
    pub(crate) retain_paragraphs: bool,
    /// The paragraphs of the last layout pass, before any line was broken,
    /// when [`Self::retain_paragraphs`] is set.
    pub(crate) retained: Option<RetainedParagraphs>,
    // One-shot shaped text for matching local roots in the next window.
    pub(crate) window_paragraphs: Option<WindowParagraphs>,
    // Screen layout can reuse individual paragraphs across element cascades.
    pub(crate) screen: Option<super::assign::ScreenParagraphs>,
}

pub(crate) struct WindowParagraphs {
    pub(crate) key: RetainedKey,
    pub(crate) paragraphs: Vec<Option<Paragraph>>,
}

/// Paragraphs built by one layout pass, with what they were built from.
///
/// Paragraphs depend on the content, target counters, element cascade and fonts.
/// Passes that only change page sizes can reuse them and break lines again.
pub(crate) struct RetainedParagraphs {
    pub(crate) key: RetainedKey,
    // A placement probe can return these paragraphs after a target changes.
    pub(super) target_values: Option<Arc<crate::TargetValues>>,
    /// Each root with its paragraph, in ascending index order.
    pub(crate) roots: Vec<(usize, IfcRoot)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ParagraphFonts {
    pub(super) layer: u32,
    pub(super) generations: (u64, Option<u64>),
}

/// What a set of retained paragraphs was built from. Document mutations drop
/// the retained paragraphs. The key covers inputs that change independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RetainedKey {
    pub(crate) element_generation: u64,
    pub(super) fonts: ParagraphFonts,
    pub(crate) node_count: usize,
    pub(crate) continuation_break: Option<(usize, u32)>,
    pub(crate) anonymous_cells: usize,
    /// Anonymous tables come before the cells among the layout keys, so
    /// their number moves the cell keys too.
    pub(crate) anonymous_tables: usize,
}

/// How a layout pass built its paragraphs.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfcBuildMode {
    /// One after the other, on the calling thread.
    Sequential,
    /// On several threads, one layout context per worker.
    Parallel,
    /// Reused from the previous pass over the same document and cascade.
    Retained,
}

/// Below this many paragraphs the thread overhead outweighs the gain.
pub(crate) const DEFAULT_PARALLEL_THRESHOLD: usize = 32;

impl IfcState {
    pub(crate) fn new(fonts: FontCollection, limits: Limits) -> Self {
        Self {
            fonts,
            assigned_fonts: None,
            limits,
            layout_cx: LayoutContext::new(),
            standalone_calls: AtomicUsize::new(0),
            standalone_memo: super::standalone::StandaloneMemo::default(),
            #[cfg(test)]
            intrinsic_measurements: 0,
            #[cfg(test)]
            line_measurements: 0,
            parallel_threshold: DEFAULT_PARALLEL_THRESHOLD,
            parallel_build: true,
            last_build: None,
            page_width: None,
            retain_paragraphs: false,
            retained: None,
            window_paragraphs: None,
            screen: None,
        }
    }
}

// `Line` and `FontCollection` have no `Debug`, so these are written by hand.
impl fmt::Debug for IfcRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IfcRoot")
            .field("writing_mode", &self.writing_mode)
            .field("options", &self.options)
            .field("indent", &self.indent)
            .field("lines", &self.lines)
            .field("boxes", &self.boxes)
            .field("rtl", &self.rtl)
            .field("offsets", &self.offsets)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for IfcLines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IfcLines")
            .field("width", &self.width)
            .field("lines", &self.lines.len())
            .field("height", &self.height)
            .field("beside_floats", &self.beside_floats)
            .field("below_floats", &self.below_floats)
            .field("escaping_margin", &self.escaping_margin.resolve())
            .field("shifts", &self.shifts)
            .field(
                "fragment_box_placements",
                &self.fragment_box_placements.len(),
            )
            .finish()
    }
}

impl fmt::Debug for IfcState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IfcState")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

// The layout context is per-owner scratch space and the call count, the
// shaped-run memo, the last build and the retained paragraphs belong to its
// document, so a clone starts fresh. The build policy is kept: a clone holds the same font
// collection.
impl Clone for IfcState {
    fn clone(&self) -> Self {
        Self {
            parallel_threshold: self.parallel_threshold,
            parallel_build: self.parallel_build,
            assigned_fonts: self.assigned_fonts,
            ..Self::new(self.fonts.clone(), self.limits.clone())
        }
    }
}

#[cfg(test)]
mod tests;
