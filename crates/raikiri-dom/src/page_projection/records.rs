use super::fragment::OverflowClip;
use raikiri_traits::{NodeId, PageBox};
#[cfg(test)]
use std::collections::BTreeMap;

/// Resolved geometry metadata for one page in a page-fragment stream.
///
/// The values are page-local physical metadata: `content_box.x/y` is the
/// offset from the physical page origin, while a [`PageFragmentItem`]'s
/// rectangle is relative to that content-box origin. A producer supplies one
/// value per page when page size, margins, or insets vary; consumers must not
/// recompute these values from `page_name`.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragmentPageGeometry {
    /// Zero-based page index to which this metadata belongs.
    pub(crate) page_index: u32,
    /// Resolved physical page box in CSS pixels.
    pub(crate) page_box: PageBox,
    /// Resolved page margins in CSS pixels.
    pub(crate) margins: PageFragmentInsets,
    /// Resolved border/padding inset inside the page margin area.
    pub(crate) content_insets: PageFragmentInsets,
    /// Page-local physical origin and flow dimensions in CSS pixels.
    ///
    /// `x/y` is the offset a consumer adds once to an item rectangle. The
    /// current producer keeps horizontal page insets out of the flow
    /// containing-block width, so `width` is the scheduled flow width while
    /// `x/y` still includes the resolved margin and inset.
    pub(crate) content_box: PageFragmentRect,
    /// Physical orientation derived from `page_box`.
    pub(crate) orientation: PageFragmentOrientation,
}

impl PageFragmentPageGeometry {
    /// Construct resolved metadata for one page.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        page_index: u32,
        page_box: PageBox,
        margins: PageFragmentInsets,
        content_insets: PageFragmentInsets,
        content_box: PageFragmentRect,
        orientation: PageFragmentOrientation,
    ) -> Self {
        Self {
            page_index,
            page_box,
            margins,
            content_insets,
            content_box,
            orientation,
        }
    }

    /// Return the same metadata for another page index.
    pub(crate) fn with_page_index(mut self, page_index: u32) -> Self {
        self.page_index = page_index;
        self
    }
}

/// One committed page of neutral layout geometry.
///
/// The producer is `raikiri-dom`'s pagination layer. The type deliberately
/// carries only CSS-px geometry and neutral identifiers; it does not expose
/// Taffy, the inline engine, `raikiri_style`, or a renderer-specific drawable
/// payload.
/// Its [`items`](Self::items) are ordered deterministically by the
/// pagination producer.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragment {
    /// Zero-based page index.
    pub(crate) page_index: u32,
    /// Resolved physical page box in CSS pixels.
    pub(crate) page_box: PageBox,
    /// Resolved page margins in CSS pixels.
    pub(crate) margins: PageFragmentInsets,
    /// Resolved border/padding inset inside the page margin area.
    pub(crate) content_insets: PageFragmentInsets,
    /// Page-local physical origin and flow dimensions in CSS pixels.
    ///
    /// `x/y` is the offset a consumer adds once to an item rectangle. The
    /// current producer keeps horizontal page insets out of the flow
    /// containing-block width, so `width` is the scheduled flow width while
    /// `x/y` still includes the resolved margin and inset.
    pub(crate) content_box: PageFragmentRect,
    /// The page's origin in the shared document body-content coordinate space.
    pub(crate) content_origin_y: f32,
    /// The page's slice of the shared flow space, from `content_origin_y` to
    /// where the next page starts; `None` for an empty or non-finite slice.
    pub(crate) flow_range: Option<(f32, f32)>,
    /// The physical axis the shared flow space runs along.
    pub(crate) flow_axis: FlowAxis,
    /// Resolved page name, if the page context selected one.
    pub(crate) page_name: Option<String>,
    /// Physical orientation derived from the resolved page box.
    pub(crate) orientation: PageFragmentOrientation,
    /// Per-node placements intersecting this page, in deterministic order.
    pub(crate) items: Vec<PageFragmentItem>,
}

impl PageFragment {
    /// Construct an empty page fragment snapshot.
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Construct a page snapshot from independently resolved page metadata.
    pub(crate) fn with_page_geometry(
        page_index: u32,
        geometry: PageFragmentPageGeometry,
        content_origin_y: f32,
        page_name: Option<String>,
    ) -> Self {
        Self {
            page_index,
            page_box: geometry.page_box,
            margins: geometry.margins,
            content_insets: geometry.content_insets,
            content_box: geometry.content_box,
            content_origin_y,
            flow_range: None,
            flow_axis: FlowAxis::Y,
            page_name,
            orientation: geometry.orientation,
            items: Vec::new(),
        }
    }

    /// Construct a page snapshot with resolved metadata and no items.
    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub(crate) fn with_metadata(
        page_index: u32,
        page_box: PageBox,
        margins: PageFragmentInsets,
        content_insets: PageFragmentInsets,
        content_box: PageFragmentRect,
        content_origin_y: f32,
        page_name: Option<String>,
        orientation: PageFragmentOrientation,
    ) -> Self {
        Self::with_page_geometry(
            page_index,
            PageFragmentPageGeometry::new(
                page_index,
                page_box,
                margins,
                content_insets,
                content_box,
                orientation,
            ),
            content_origin_y,
            page_name,
        )
    }

    /// Whether this page lists the normal-flow line of `root` from `top` to
    /// `bottom` in the shared flow space, where layout put it.
    ///
    /// A page lists the line holding its center where it is painted (see
    /// [`FlowAxis::line_extent`]). Down the page, a line that reaches into
    /// the page's slice of the flow paints there too, as the built-in
    /// painter draws it, so the page lists it as well, when it reaches in
    /// both where layout put it and where it is painted; its text still goes
    /// with one page (see `PositionedGlyphRun::owns_text`). A paragraph
    /// whose lines stack along x goes with the page holding the center of
    /// each line, as the built-in painter keeps it whole. A page without
    /// flow geometry lists no line.
    pub(crate) fn owns_line(&self, root: &ProjectedTextRoot, top: f32, bottom: f32) -> bool {
        self.flow_range.is_some_and(|(start, end)| {
            let (low, high) = self.flow_axis.line_extent(root, top, bottom);
            let reaches = |top: f32, bottom: f32| top < end - 0.01 && bottom > start + 0.01;
            crate::layout::line_center_on_page(low, high, start, end)
                || matches!(self.flow_axis, FlowAxis::Y)
                    && !root.lines_along_x
                    && reaches(top, bottom)
                    && reaches(low, high)
        })
    }

    /// How far layout-space content moves to its place on this page,
    /// relative to the page's content box. Content repeated on every page
    /// does not move.
    pub(crate) fn flow_shift(&self, repeat: bool) -> (f32, f32) {
        if repeat {
            (0.0, 0.0)
        } else {
            self.flow_axis.page_shift(self.content_origin_y)
        }
    }

    /// Whether this page contains no visible node placements.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The physical axis along which the shared flow space, and so the pages
/// cutting it, runs.
///
/// Layout space is physical. Along `Y`, the flow coordinate of a point is
/// its y. Along `X`, the pages of a root whose blocks stack on vertical axes
/// follow the root's block axis across the page area `width` wide that the
/// root was laid out in: the flow coordinate of a point is its distance from
/// the right edge of that area when the flow runs right to left, and its x
/// otherwise. A page area `page_width` wide holds its slice of the flow
/// against its own right edge in that case.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum FlowAxis {
    /// The flow runs down the page.
    #[default]
    Y,
    /// The flow runs across the page.
    X {
        /// The flow runs from right to left.
        right_to_left: bool,
        /// Width of the page area the root was laid out in.
        width: f32,
        /// Width of the area of the page holding the content.
        page_width: f32,
    },
}

impl FlowAxis {
    /// `(x, y, width, height)` of a layout-space rectangle in flow space,
    /// where the flow runs down the y axis.
    pub(crate) fn to_flow(self, rect: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (x, y, width, height) = rect;
        match self {
            Self::Y => rect,
            Self::X {
                right_to_left: true,
                width: area,
                ..
            } => (y, area - x - width, height, width),
            Self::X { .. } => (y, x, height, width),
        }
    }

    /// The rectangle relative to the page's content box of a rectangle
    /// placed on the page in flow space, whose flow coordinate is relative to
    /// the page's slice.
    pub(crate) fn to_layout(self, rect: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (x, y, width, height) = rect;
        match self {
            Self::Y => rect,
            Self::X {
                right_to_left: true,
                page_width,
                ..
            } => (page_width - y - height, x, height, width),
            Self::X { .. } => (y, x, height, width),
        }
    }

    /// The flow-space sides `(top, right, bottom, left)` of layout-space
    /// insets.
    pub(crate) fn sides_to_flow(self, insets: PageFragmentInsets) -> PageFragmentInsets {
        let PageFragmentInsets {
            top,
            right,
            bottom,
            left,
        } = insets;
        match self {
            Self::Y => insets,
            Self::X {
                right_to_left: true,
                ..
            } => PageFragmentInsets::new(right, bottom, left, top),
            Self::X { .. } => PageFragmentInsets::new(left, bottom, right, top),
        }
    }

    /// The extent along the flow that decides which page owns the line of
    /// `root` from `top` to `bottom`, which are the line's block-axis edges
    /// measured as `root.y` plus the line's offset from the content box's
    /// block-start edge. [`PageFragment::owns_line`] tests its center against a
    /// page.
    ///
    /// Along x, the lines of a paragraph on vertical axes stack along the
    /// flow from the block-start edge of its content box; a paragraph on
    /// horizontal axes is never cut by these pages, so each of its lines
    /// goes with the paragraph's content box.
    pub(crate) fn line_extent(self, root: &ProjectedTextRoot, top: f32, bottom: f32) -> (f32, f32) {
        if self == Self::Y {
            // A box the painter moves by its relative offset is cut where it
            // is painted.
            return (top + root.painted_shift, bottom + root.painted_shift);
        }
        let (_, start, _, extent) = self.to_flow((root.x, root.y, root.width, 0.0));
        if root.lines_along_x {
            (start + (top - root.y), start + (bottom - root.y))
        } else {
            (start, start + extent)
        }
    }

    /// How far layout-space content moves to its place on the page whose
    /// slice of the flow starts at `start`, relative to the page's content
    /// box.
    pub(crate) fn page_shift(self, start: f32) -> (f32, f32) {
        match self {
            Self::Y => (0.0, -start),
            Self::X {
                right_to_left: true,
                width,
                page_width,
            } => (start + page_width - width, 0.0),
            Self::X { .. } => (-start, 0.0),
        }
    }
}

/// Fragment clips for the text placements of a single projection. Most
/// paragraphs have no clip. Consecutive placements in a column often share one.
#[derive(Debug, Default, Clone)]
pub(crate) struct TextRootClips(Vec<raikiri_traits::PaintClip>);

impl TextRootClips {
    pub(crate) fn store(
        &mut self,
        clip: Option<raikiri_traits::PaintClip>,
    ) -> Option<std::num::NonZeroUsize> {
        let clip = clip?;
        if self.0.last() != Some(&clip) {
            self.0.push(clip);
        }
        std::num::NonZeroUsize::new(self.0.len())
    }

    pub(crate) fn get(&self, id: std::num::NonZeroUsize) -> raikiri_traits::PaintClip {
        self.0[id.get() - 1]
    }
}

/// A paragraph or standalone list marker, at its origin in
/// the shared flow space (the space of [`PageFragment::content_origin_y`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProjectedTextRoot {
    /// Internal text key (a DOM node, anonymous cell or generated marker).
    pub(crate) node: usize,
    /// Left edge of the content box.
    pub(crate) x: f32,
    /// Top edge of the content box.
    pub(crate) y: f32,
    /// Width of the content box; zero for a marker.
    pub(crate) width: f32,
    /// The paragraph's lines stack along x, from its block-start edge.
    pub(crate) lines_along_x: bool,
    /// The paragraph is inside a subtree repeated on every page.
    pub(crate) is_repeat: bool,
    /// Restrict this placement to its committed column, when reached through a fragment.
    pub(crate) fragmentainer: Option<usize>,
    /// One-based index of the intersected fragment clip in shared flow coordinates.
    pub(crate) fragment_clip: Option<std::num::NonZeroUsize>,
    /// Placement-specific overflow ancestors, including this paragraph's local clip.
    pub(crate) overflow_chain: Option<usize>,
    /// How far down the painter moves the paragraph by the relative offsets
    /// that layout leaves to it, which decide the pages its lines are drawn
    /// on.
    pub(crate) painted_shift: f32,
}

/// A CSS-px rectangle used by page-fragment metadata and placements.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragmentRect {
    /// Left edge or x coordinate in CSS pixels.
    pub(crate) x: f32,
    /// Top edge or y coordinate in CSS pixels.
    pub(crate) y: f32,
    /// Width in CSS pixels.
    pub(crate) width: f32,
    /// Height in CSS pixels.
    pub(crate) height: f32,
}

impl PageFragmentRect {
    /// Construct a CSS-px rectangle.
    pub(crate) fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Effective page margin or border/padding inset in CSS pixels.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragmentInsets {
    /// Top inset.
    pub(crate) top: f32,
    /// Right inset.
    pub(crate) right: f32,
    /// Bottom inset.
    pub(crate) bottom: f32,
    /// Left inset.
    pub(crate) left: f32,
}

impl PageFragmentInsets {
    /// Construct four CSS-px insets.
    pub(crate) fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// Physical orientation of a resolved page fragment.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) enum PageFragmentOrientation {
    /// Page width is less than or equal to page height.
    #[default]
    Portrait,
    /// Page width is greater than page height.
    Landscape,
}

/// Neutral kind classification for one page placement.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) enum PageFragmentKind {
    /// Element or container border-box placement.
    #[default]
    Box,
    /// Text-node placement.
    Text,
    /// Replaced-element placement such as an image.
    Replaced,
}

/// One source-node placement on a page.
///
/// This is the neutral counterpart to fulgur's `Fragment`: `page_index` is
/// zero-based and `rect` is expressed in CSS pixels relative to the containing
/// page's `content_box` origin. To place it in the physical page coordinate
/// system, add `PageFragment::content_box.x/y` exactly once; do not add
/// `content_origin_y`, which is only the shared document-space slice selector.
/// The containing [`PageFragment`] carries the resolved page metadata; the
/// duplicated index keeps node-centric geometry usable without retaining the
/// page-vector wrapper.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragmentItem {
    /// Zero-based page index containing this placement.
    pub(crate) page_index: u32,
    /// Stable source DOM node identifier.
    pub(crate) node_id: NodeId,
    /// Fragment-local border-box rectangle in CSS pixels.
    pub(crate) rect: PageFragmentRect,
    /// Neutral placement classification.
    pub(crate) kind: PageFragmentKind,
    /// Column index local to the owning multicolumn context; zero outside columns.
    pub(crate) fragmentainer: u32,
    /// Explicit fragment clip relative to this page's content origin.
    pub(crate) fragment_clip: Option<Box<raikiri_traits::PaintClip>>,
    /// Placement-specific overflow ancestors of this box or text placement.
    pub(crate) overflow_chain: Option<usize>,
    /// This element placement's own overflow source, separate from its ancestors.
    pub(crate) own_overflow_source: Option<usize>,
    /// Zero-based fragment ordinal for this source node.
    pub(crate) fragment_index: u32,
    /// Total number of placements for this source node in the snapshot.
    pub(crate) fragment_count: u32,
    /// True when this placement repeats the complete source content.
    pub(crate) is_repeat: bool,
    /// The complete repeat belongs only to this table's pages.
    pub(crate) is_table_header_repeat: bool,
    /// The table repeat is of the table's footer group.
    pub(crate) is_table_footer_repeat: bool,
    /// Optional line range for a text placement (`start..end`, end exclusive).
    /// Non-text placements leave this as `None`.
    pub(crate) line_range: Option<PageFragmentLineRange>,
    /// Top of the whole border box, before the page cut it, in the same
    /// coordinates as `rect.y`; negative when the box starts on an earlier
    /// page.
    pub(crate) box_y: f32,
    /// Height of the whole border box, before the page cut it.
    pub(crate) box_height: f32,
    /// Top of the whole border box along the flow, relative to the page's
    /// slice of it; negative when the box starts on an earlier page. Equal
    /// to `box_y` when the flow runs down the page.
    pub(crate) flow_box_y: f32,
    /// Whole element content box before pagination, relative to the page's
    /// content origin. Text placements do not have an element content box.
    pub(crate) content_rect: Option<PageFragmentRect>,
}

/// Neutral link metadata attached to a page-local event.
///
/// The raw, trimmed `href` is preserved exactly as a string. URL resolution,
/// fragment lookup, and renderer-specific annotation construction remain
/// consumer responsibilities.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) struct PageFragmentLink {
    /// Source element's `href` attribute after surrounding whitespace is trimmed.
    pub(crate) href: String,
}

impl PageFragmentLink {
    /// Construct link metadata from an `href` value.
    pub(crate) fn new(href: impl Into<String>) -> Self {
        Self { href: href.into() }
    }
}

/// One page-local link event.
///
/// `anchor_node_id` identifies the owning `<a>` element while
/// `placement_node_id` identifies the exact [`PageFragmentItem`] whose
/// geometry is copied into this event. This distinction preserves link
/// identity when an anchor wraps text or replaced descendants.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub(crate) struct PageFragmentLinkEvent {
    /// Stable source DOM node identifier of the owning anchor element.
    pub(crate) anchor_node_id: NodeId,
    /// Stable source DOM node identifier of the correlated placement.
    pub(crate) placement_node_id: NodeId,
    /// Zero-based page containing the placement.
    pub(crate) page_index: u32,
    /// Page-local CSS-pixel geometry copied from the placement.
    pub(crate) rect: PageFragmentRect,
    /// Fragment ordinal copied from the placement.
    pub(crate) fragment_index: u32,
    /// Total placements for this source node in the snapshot.
    pub(crate) fragment_count: u32,
    /// Whether the placement is a complete repeated copy.
    pub(crate) is_repeat: bool,
    /// Text line range copied from a text placement, if available.
    pub(crate) line_range: Option<PageFragmentLineRange>,
    /// Neutral link destination.
    pub(crate) link: PageFragmentLink,
}

impl PageFragmentLinkEvent {
    /// Construct a link event from a page placement.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        anchor_node_id: NodeId,
        placement_node_id: NodeId,
        page_index: u32,
        rect: PageFragmentRect,
        fragment_index: u32,
        fragment_count: u32,
        is_repeat: bool,
        line_range: Option<PageFragmentLineRange>,
        link: PageFragmentLink,
    ) -> Self {
        Self {
            anchor_node_id,
            placement_node_id,
            page_index,
            rect,
            fragment_index,
            fragment_count,
            is_repeat,
            line_range,
            link,
        }
    }
}

/// Neutral page-local consumer event vocabulary.
///
/// The link variant is deliberately the only initial event. It is sufficient
/// for a consumer to create its own link annotation while keeping PDF,
/// accessibility, and renderer-specific annotation values out of this crate.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub(crate) enum PageFragmentEvent {
    /// A visible source link placement.
    Link(PageFragmentLinkEvent),
}

impl PageFragmentItem {
    /// Construct one page placement.
    pub(crate) fn new(
        node_id: NodeId,
        rect: PageFragmentRect,
        kind: PageFragmentKind,
        fragment_index: u32,
        fragment_count: u32,
        is_repeat: bool,
    ) -> Self {
        Self {
            page_index: 0,
            node_id,
            rect,
            kind,
            fragmentainer: 0,
            fragment_clip: None,
            overflow_chain: None,
            own_overflow_source: None,
            fragment_index,
            fragment_count,
            is_repeat,
            is_table_header_repeat: false,
            is_table_footer_repeat: false,
            line_range: None,
            box_y: rect.y,
            box_height: rect.height,
            flow_box_y: rect.y,
            content_rect: None,
        }
    }

    /// Set the whole border box's top and height, before the page cut it.
    pub(crate) fn with_box_extent(mut self, box_y: f32, box_height: f32) -> Self {
        self.box_y = box_y;
        self.box_height = box_height;
        self.flow_box_y = box_y;
        self
    }

    /// Set the whole border box's top along the flow, when the flow does
    /// not run down the page.
    pub(crate) fn with_flow_box_y(mut self, flow_box_y: f32) -> Self {
        self.flow_box_y = flow_box_y;
        self
    }

    /// Attach the resolved content geometry of this element placement.
    pub(crate) fn with_content_rect(mut self, rect: Option<PageFragmentRect>) -> Self {
        self.content_rect = rect;
        self
    }

    /// Set the zero-based page containing this placement.
    pub(crate) fn with_page_index(mut self, page_index: u32) -> Self {
        self.page_index = page_index;
        self
    }

    /// Attach a line range to a text placement.
    pub(crate) fn with_line_range(mut self, line_range: PageFragmentLineRange) -> Self {
        self.line_range = Some(line_range);
        self
    }

    /// Whether this node is split across multiple non-repeated placements.
    #[cfg(test)]
    pub(crate) fn is_split(&self) -> bool {
        !self.is_repeat && self.fragment_count > 1
    }
}

/// Node-centric geometry collected from page snapshots.
///
/// This is the neutral counterpart to fulgur's `PaginationGeometry`: the
/// `fragments` vector is ordered by page and fragment index, while
/// `is_repeat` distinguishes complete per-page copies from split content. The
/// `raikiri-dom` producer emits repeat placements for fixed-position subtrees
/// when its existing layout produces the subtree geometry. Eligible first
/// table-header groups have complete copies only on their table's pages,
/// using placements and body-space reservations owned by pagination.
/// Table footers remain ordinary in-flow content.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg(test)]
pub(crate) struct PageFragmentGeometry {
    /// Stable source DOM node identifier.
    pub(crate) node_id: NodeId,
    /// Placements for this node in ascending page order.
    pub(crate) fragments: Vec<PageFragmentItem>,
    /// True when every placement repeats the complete source content.
    pub(crate) is_repeat: bool,
}

#[cfg(test)]
impl PageFragmentGeometry {
    /// Construct empty node-centric geometry.
    pub(crate) fn new(node_id: NodeId, is_repeat: bool) -> Self {
        Self {
            node_id,
            fragments: Vec::new(),
            is_repeat,
        }
    }

    /// Whether this node's placements represent split content.
    #[cfg(test)]
    pub(crate) fn is_split(&self) -> bool {
        !self.is_repeat && self.fragments.len() > 1
    }
}

/// Deterministic NodeId-ordered page geometry table.
///
/// `BTreeMap` iteration yields the same stable source-node order as the
/// pagination producer, independent of DOM traversal implementation details.
#[cfg(test)]
pub(crate) type PageFragmentGeometryTable = BTreeMap<NodeId, PageFragmentGeometry>;

/// Inclusive/exclusive line range carried by a text page placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) struct PageFragmentLineRange {
    /// First line index, inclusive.
    pub(crate) start: u32,
    /// Last line index, exclusive.
    pub(crate) end: u32,
}

impl PageFragmentLineRange {
    /// Construct a line range.
    pub(crate) fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// Whether the range contains no lines.
    #[cfg(test)]
    pub(crate) fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

#[cfg(test)]
mod tests;

/// Whole-box source geometry retained once, independently of page count.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OverflowClipSource {
    pub(crate) border_box: raikiri_traits::PaintRect,
    pub(crate) geometry: crate::paint_rules::OverflowClipGeometry,
    pub(crate) is_repeat: bool,
}

/// One shared overflow source reached through a repeated column placement.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlacementOverflowClipSource {
    pub(crate) node: NodeId,
    pub(crate) parent: Option<usize>,
    pub(crate) source: OverflowClipSource,
}

impl OverflowClipSource {
    pub(crate) fn on_page(self, node: NodeId, page: &PageFragment) -> OverflowClip {
        let mut border_box = self.border_box;
        let (dx, dy) = page.flow_shift(self.is_repeat);
        border_box.x += page.content_box.x + dx;
        border_box.y += page.content_box.y + dy;
        OverflowClip {
            node,
            border_box,
            clip: self.geometry.at(border_box),
        }
    }
}
