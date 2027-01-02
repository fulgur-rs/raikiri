//! Arena node type for raikiri-dom's Document.
//!
//! A flat struct whose union represents three node types: Element, Text, and
//! Document (root). Fields are crate-private (mutated only within raikiri-dom);
//! external consumers access them through the `raikiri_traits::Dom / Node / Element`
//! traits.

mod box_properties;
mod text_content;
pub(crate) use text_content::TextContent;

use box_properties::BoxProperties;
pub(crate) use box_properties::BoxPropertiesRef;
use raikiri_layout_geometry::{BoxLayout, Size};
use raikiri_layout_style::values::{Display, Position};
use smol_str::SmolStr;

use crate::layout::dispatch::content_limits::ContentLimits;
use crate::layout::taffy_adapter::LayoutCache;

use raikiri_style::property::{
    BorderCollapseValue, BreakBetween, BreakInside, CaptionSideValue, DisplayValue, PositionValue,
    Sides, TableLayoutValue, TextAlign, TextAlignLast, VerticalAlign, WritingMode,
};
use raikiri_style::{ComputedBorder, ComputedBorderSpacing, ComputedTextIndent};
use raikiri_traits::{IntrinsicBox, NodeKind, PaintRect};

bitflags::bitflags! {
    /// Per-node boolean attributes. Their **raw bit values exactly match**
    /// blitz `NodeFlags`.
    ///
    /// blitz reference (blitz-dom/src/node/node.rs:50-58):
    /// ```text
    /// const IS_INLINE_ROOT = 0b00000001;   // = 1 << 0
    /// const IS_TABLE_ROOT  = 0b00000010;   // = 1 << 1
    /// const IS_IN_DOCUMENT = 0b00000100;   // = 1 << 2
    /// ```
    ///
    /// Bit 0 (blitz's `IS_INLINE_ROOT`) is unused: paragraphs are marked by
    /// [`IS_IFC_ROOT`](Self::IS_IFC_ROOT) instead. `IS_TABLE_ROOT` keeps
    /// blitz's bit position.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    #[doc(hidden)]
    pub struct NodeFlags: u32 {
        /// Table formatting context root, reserved for future use at the same
        /// bit position as blitz.
        const IS_TABLE_ROOT = 1 << 1;
        /// Whether this node belongs to the flat tree. Clear for nodes
        /// unreachable from the Document root (detached subtrees, including a
        /// `<template>` element's contents fragment) and for Comment /
        /// ProcessingInstruction nodes; set for nodes reachable from the
        /// Document root through flat-tree parents. Ordinary light-DOM
        /// children appended directly under a `<template>` element stay set —
        /// only the associated contents fragment is inert. Future shadow DOM /
        /// slot support will use this bit for "shadow-including tree"
        /// semantics, including direct host children not assigned to a slot
        /// and light-DOM descendants outside the shadow root.
        ///
        /// Maintenance points:
        /// - Parse: a single-pass DFS sets or clears it in the
        ///   `mark_in_document_flags` phase of `raikiri-html::sink::finish`.
        /// - Future mutation runtime: mutator equivalents of
        ///   `process_added_subtree` / `process_removed_subtree` set or unset it.
        const IS_IN_DOCUMENT = 1 << 2;
        /// Outermost inline SVG root, painted as one replaced item.
        const IS_INLINE_SVG_ROOT = 1 << 3;
        /// Node belongs to the source subtree of an inline SVG root.
        const IN_INLINE_SVG_SUBTREE = 1 << 4;
        /// Block root laid out by the shodo inline engine. Its DOM children
        /// are hidden from taffy (see `Node::layout_children`): the root is
        /// measured as a leaf from its paragraph.
        const IS_IFC_ROOT = 1 << 5;
        /// Descendant of an [`IS_IFC_ROOT`](Self::IS_IFC_ROOT) node, laid out
        /// as part of that root's paragraph.
        const IN_IFC_SUBTREE = 1 << 6;
        /// Atomic inline removed from its line by a `text-overflow`
        /// ellipsis: it keeps its box but is not painted.
        const HIDDEN_BY_TEXT_OVERFLOW = 1 << 7;
        /// The document element, whose principal box establishes a BFC.
        const IS_ROOT_ELEMENT = 1 << 8;
        /// A box that roots its own block formatting context. Set for a
        /// block-level HTML `fieldset` by [`Node::set_box_properties`], and
        /// for a size query container by the style bridge.
        const ROOTS_BLOCK_CONTEXT = 1 << 9;
        /// The table is laying this cell out at its final physical size on
        /// vertical axes. Measurement passes retain the horizontal table path.
        const FINAL_VERTICAL_TABLE_CELL = 1 << 10;
        /// The collapsed borders of this cell are centered on its grid lines:
        /// its box holds the inner half of each, the outer half lies beyond.
        const CENTERED_COLLAPSED_BORDERS = 1 << 11;
        /// This collapsing table's cells center their borders on the grid
        /// lines: its used border is the outer half of the widest line along
        /// each edge, and its own lines are centered on its edge grid lines.
        const CENTERED_COLLAPSED_TABLE = 1 << 12;
    }
}

/// Element attribute with its parsed namespace and prefix.
#[derive(Debug, Clone)]
pub(crate) struct Attr {
    pub(crate) namespace: Option<SmolStr>,
    pub(crate) prefix: Option<SmolStr>,
    pub(crate) local: SmolStr,
    pub(crate) value: SmolStr,
}

/// NodeData: a tagged union of kind-specific fields.
///
/// Its shape corresponds to blitz `blitz-dom::node::node::NodeData`. Field names
/// match to allow a future nominal blitz-compatible conversion
/// (`match data { NodeData::Element(e) => BlitzElement { ... }, ... }`). As in blitz,
/// only the `Element` variant is boxed: its many fields therefore do not increase
/// the size of the Text and Document variants.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[doc(hidden)]
pub enum NodeData {
    /// HTML / XML element (tag_name + attributes + namespace + inline_style +
    /// template_contents slot).
    Element(Box<ElementData>),
    /// Character data node.
    Text(TextData),
    /// Document root (the virtual node at arena index 0).
    Document,
    /// HTML / XML comment node (`<!-- ... -->`). Previously stored as an Element
    /// tagged `"#comment"` and stripped in sink.finish(), it now has a permanent
    /// variant. It holds character data but is not an Element
    /// (`kind() == NodeKind::Comment`, `as_element() == None`).
    /// `mark_in_document_flags` explicitly clears its `IS_IN_DOCUMENT` bit, so
    /// cascade, paint, layout, and stylesheet extraction traversals all skip it
    /// through the `is_in_document()` gate. For defense in depth, this avoids
    /// scattering extra `matches!(kind, Comment)` gates across traversals.
    Comment(SmolStr),
    /// Processing instruction node (`<?target data?>`). Holds the target and
    /// data pair. As above, clearing `IS_IN_DOCUMENT` naturally excludes it
    /// from traversals.
    ProcessingInstruction {
        /// PI target (the `xml-stylesheet` part of `<?xml-stylesheet ...?>`).
        target: SmolStr,
        /// PI data (the `href="..."` part of `<?xml-stylesheet href="..."?>`).
        data: SmolStr,
    },
    /// Document fragment root (the virtual root of a detached subtree, such as
    /// `<template>` contents). This permanent variant replaces the former Element
    /// with a `"#document-fragment"` pseudo-tag.
    /// `kind() == NodeKind::DocumentFragment`, `as_element() == None`.
    /// Because it is unreachable from the Document root,
    /// `mark_in_document_flags` naturally clears its `IS_IN_DOCUMENT` bit.
    DocumentFragment,
}

impl NodeData {
    /// Mutably borrow the Element variant within the crate for Document setters.
    #[inline]
    pub(crate) fn as_element_mut(&mut self) -> Option<&mut ElementData> {
        match self {
            NodeData::Element(e) => Some(e.as_mut()),
            _ => None,
        }
    }
}

/// Element-only data corresponding to blitz `ElementData`.
///
/// `template_contents` holds the arena index of a `<template>` element's
/// contents fragment root. This live slot is populated through
/// [`crate::Document::allocate_template_fragment_root`] when the raikiri-html
/// sink observes `ElementFlags::template=true` in `create_element`.
/// See the field's documentation for details.
#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct ElementData {
    /// HTML / XML tag name (for example, `"p"` or `"div"`), copied from
    /// html5ever's QualName.local into a SmolStr.
    pub(crate) tag_name: SmolStr,
    /// Raw string from the HTML `style="..."` attribute (populated only for
    /// Elements). The Element trait contract exposes an empty `style=""` as
    /// `None`, but storage here retains the raw value without normalization.
    pub(crate) inline_style: Option<SmolStr>,
    /// Attributes with their namespace / prefix (source order retained).
    /// The `style` attribute is stored separately in
    /// [`ElementData::inline_style`] and is not included here.
    pub(crate) attributes: Vec<Attr>,
    extra: Option<Box<ElementExtras>>,
}

/// State used by namespaced elements, sampled animations, templates and
/// replaced content. Ordinary HTML elements read the empty state without
/// allocating it, including in copies made for streaming page layout.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct ElementExtras {
    /// Sampled animation declarations, separate from the authored style attribute.
    pub(crate) animation_style: Option<SmolStr>,
    /// Element namespace URI (`Some` only for non-HTML; the HTML default uses
    /// `None` as the optimized path). For example,
    /// `Some("http://www.w3.org/2000/svg")`.
    pub(crate) namespace: Option<SmolStr>,
    /// Element prefix preserved from the parsed qualified name.
    pub(crate) prefix: Option<SmolStr>,
    /// Arena index of a `<template>` element's contents fragment root
    /// (represented by the `NodeData::DocumentFragment` variant).
    ///
    /// When the raikiri-html sink observes html5ever's
    /// `ElementFlags::template = true` in `create_element`, it allocates a
    /// detached [`NodeData::DocumentFragment`] node through
    /// [`crate::Document::allocate_template_fragment_root`] and stores its arena
    /// index here. `TreeSink::get_template_contents` returns this slot, after
    /// which html5ever appends template contents beneath the fragment root
    /// (the template element itself keeps no children).
    ///
    /// This has the same name and shape as blitz
    /// `blitz-dom::node::element::ElementData::template_contents`. It remains
    /// `None` if the sink does not populate it (for example, in tests that
    /// construct nodes directly without template detection, or in future
    /// manual construction).
    pub(crate) template_contents: Option<usize>,
    /// Resolved intrinsic size (px) for a replaced element (`<img>` only, in
    /// this scope), populated by [`crate::image_resolve::resolve_images`]
    /// before the taffy compute pass. `None` means
    /// either this element is not a resolvable replaced element, or
    /// resolution was not attempted — a missing/relative `src`, or an inert
    /// subtree the pre-pass skips. It never means "resolution failed": a
    /// resolver `Err` aborts the pre-pass and fails the render instead of
    /// leaving a size behind here (no fallback size in this scope — see
    /// `ReplacedResolver` doc for why `Err` is terminal rather than silently
    /// substituting a size).
    pub(crate) image_intrinsic_size: Option<IntrinsicBox>,
    /// For a single-line text control, the height of its line of text and the
    /// distance from the top of that line to its baseline, populated with its
    /// natural size by [`crate::text_control::resolve_text_control_sizes`].
    pub(crate) text_control_line: Option<(f32, f32)>,
    /// Materialized bitmap for an HTML `<canvas>` element, populated through
    /// [`crate::Document::set_canvas_bitmap`] and read by paint. `None` means
    /// the canvas is implicitly transparent because it has not been drawn or
    /// its resource limits prevent materialization. Stored here rather than
    /// as an attribute so `getAttribute` never observes it.
    pub(crate) canvas_bitmap: Option<CanvasBitmapStorage>,
}

impl std::ops::Deref for ElementData {
    type Target = ElementExtras;

    fn deref(&self) -> &ElementExtras {
        static EMPTY: std::sync::LazyLock<ElementExtras> =
            std::sync::LazyLock::new(ElementExtras::default);
        match &self.extra {
            Some(extra) => extra,
            None => &EMPTY,
        }
    }
}

impl std::ops::DerefMut for ElementData {
    fn deref_mut(&mut self) -> &mut ElementExtras {
        self.extra.get_or_insert_with(Box::default)
    }
}

impl ElementData {
    /// Null-namespace attribute value; see [`Node::attribute`].
    #[inline]
    pub(crate) fn attribute(&self, local: &str) -> Option<&str> {
        if local == "style" {
            return self.inline_style.as_deref();
        }
        self.attributes
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.local == local)
            .map(|attribute| attribute.value.as_str())
    }

    /// The position of the no-namespace attribute `local` in the attribute
    /// list.
    pub(crate) fn attribute_position(&self, local: &str) -> Option<usize> {
        self.attributes
            .iter()
            .position(|attribute| attribute.namespace.is_none() && attribute.local == local)
    }

    /// Namespace-qualified attribute value; see [`Node::attribute_ns`].
    #[inline]
    pub(crate) fn attribute_ns(&self, namespace: &str, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| {
                attribute.namespace.as_deref() == Some(namespace) && attribute.local == local
            })
            .map(|attribute| attribute.value.as_str())
    }
}

/// Internal ownership of current canvas pixels. Cloned nodes share immutable
/// pixels until a write separates their storage. Owned [`CanvasBitmap`] clones
/// still copy their pixels.
#[derive(Debug, Clone)]
pub(crate) struct CanvasBitmapStorage(pub(crate) std::sync::Arc<CanvasBitmap>);

impl From<CanvasBitmap> for CanvasBitmapStorage {
    fn from(bitmap: CanvasBitmap) -> Self {
        Self(std::sync::Arc::new(bitmap))
    }
}

impl std::ops::Deref for CanvasBitmapStorage {
    type Target = CanvasBitmap;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Live bitmap of an HTML `<canvas>` element (HTML Standard §4.12.5).
///
/// When materialized, `rgba` holds premultiplied-free `width * height * 4`
/// bytes in row-major order. An empty buffer represents an unmaterialized
/// transparent bitmap. Paint reads materialized pixels directly; layout reads
/// only the width/height attributes for the intrinsic size.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CanvasBitmap {
    /// Bitmap width in px (the canvas width attribute value).
    pub width: u32,
    /// Bitmap height in px (the canvas height attribute value).
    pub height: u32,
    /// Row-major RGBA8 bytes. Empty storage represents transparent black
    /// without pixel storage, either for a zero-area canvas or because of
    /// resource limits.
    pub rgba: Vec<u8>,
}

impl CanvasBitmap {
    /// A bitmap of `width` x `height` pixels held in `rgba`.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
        }
    }
}

const MAX_CANVAS_BITMAP_PIXELS: u64 = 10_000_000;
const MAX_CANVAS_BITMAP_BYTES: usize = 32 * 1024 * 1024;

/// Reason a canvas bitmap could not be materialized or stored safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CanvasBitmapError {
    /// The dimensions exceed the per-canvas pixel or byte limit.
    DimensionsTooLarge,
    /// The allocator could not reserve the backing RGBA8 buffer.
    AllocationFailed,
    /// Storing the bitmap would exceed the document-wide byte limit.
    DocumentLimitExceeded,
    /// A materialized RGBA8 buffer does not match the declared dimensions.
    InvalidRgbaLength,
    /// The bitmap dimensions differ from the canvas element's current size.
    SizeMismatch,
    /// The requested node is not an HTML canvas element.
    NotCanvas,
}

impl std::fmt::Display for CanvasBitmapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::DimensionsTooLarge => "canvas bitmap dimensions exceed the per-canvas limit",
            Self::AllocationFailed => "canvas bitmap allocation failed",
            Self::DocumentLimitExceeded => "canvas bitmap exceeds the document memory limit",
            Self::InvalidRgbaLength => "canvas bitmap has an invalid RGBA buffer length",
            Self::SizeMismatch => "canvas bitmap dimensions do not match the canvas element",
            Self::NotCanvas => "node is not a canvas element",
        })
    }
}

impl std::error::Error for CanvasBitmapError {}

impl CanvasBitmap {
    /// A transparent-black bitmap of the given size, when within resource
    /// limits. Otherwise, returns an unmaterialized transparent bitmap.
    /// Use [`CanvasBitmap::try_cleared`] when allocation failure must be
    /// distinguished from success.
    pub fn cleared(width: u32, height: u32) -> Self {
        Self::try_cleared(width, height).unwrap_or_else(|_| Self::transparent(width, height))
    }

    /// Try to materialize transparent RGBA8 pixels for a bounded canvas.
    pub fn try_cleared(width: u32, height: u32) -> Result<Self, CanvasBitmapError> {
        let len = Self::checked_rgba_len(width, height)?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(len)
            .map_err(|_| CanvasBitmapError::AllocationFailed)?;
        rgba.resize(len, 0);
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Represent transparent black without allocating a pixel buffer.
    pub fn transparent(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: Vec::new(),
        }
    }

    pub(crate) fn checked_rgba_len(width: u32, height: u32) -> Result<usize, CanvasBitmapError> {
        let pixels = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(CanvasBitmapError::DimensionsTooLarge)?;
        if pixels > MAX_CANVAS_BITMAP_PIXELS {
            return Err(CanvasBitmapError::DimensionsTooLarge);
        }
        let bytes = pixels
            .checked_mul(4)
            .ok_or(CanvasBitmapError::DimensionsTooLarge)?;
        let len = usize::try_from(bytes).map_err(|_| CanvasBitmapError::DimensionsTooLarge)?;
        if len > MAX_CANVAS_BITMAP_BYTES {
            return Err(CanvasBitmapError::DimensionsTooLarge);
        }
        Ok(len)
    }
}

/// One line-range fragment painted into a multicolumn column.
///
/// The text layout remains a single shaped object; layout records the line
/// ranges and physical column offsets here so paint can emit each fragment at
/// its own fragmentainer origin without changing DOM node identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MulticolTextFragment {
    /// Inclusive first line in the shaped layout.
    pub line_start: usize,
    /// Exclusive last line in the shaped layout.
    pub line_end: usize,
    /// Fragmentainer/column index that owns this line range.
    pub fragmentainer: usize,
    /// Horizontal offset from the text node's normal origin.
    pub x: f32,
    /// Vertical offset from the text node's normal origin.
    pub y: f32,
}

/// Text-only data corresponding nominally to blitz `TextNodeData`.
#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct TextData {
    /// Character data.
    pub(crate) text_content: TextContent,
}

/// How a box lays out its contents (CSS Display 3, 2: the inner display
/// type, refined by the layout engine that handles it).
///
/// The layout bridge classifies every node once per layout pass, after
/// paragraph roots are assigned. An element built without the bridge takes
/// the classification of its layout display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormattingContext {
    /// The element generates no box.
    None,
    /// A block container whose content is block-level boxes. Whether it
    /// establishes an independent block formatting context is left to its
    /// layout display.
    Block,
    /// A block container whose content is a paragraph, laid out by the
    /// inline engine.
    Inline,
    /// A flex container.
    Flex,
    /// A grid container.
    Grid,
    /// A table wrapper box, laid out by the table engine (CSS 2.1, 17).
    Table,
    /// A multi-column container (CSS Multi-column Layout 1, 2).
    Multicol,
    /// Character data outside any paragraph root. It generates no box of
    /// its own and is measured as an empty leaf.
    Text,
}

impl FormattingContext {
    /// The classification of a box known only by its layout display.
    pub(crate) fn from_layout_display(display: Display) -> Self {
        match display {
            Display::None => Self::None,
            Display::Flex => Self::Flex,
            Display::Grid => Self::Grid,
            Display::Block | Display::FlowRoot => Self::Block,
        }
    }

    /// Whether the box is a flex or grid container, whose items its own
    /// algorithm places.
    pub(crate) fn is_flex_or_grid(self) -> bool {
        matches!(self, Self::Flex | Self::Grid)
    }
}

/// One in-flow item's resolved grid row range and area start on layout axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GridItemRow {
    pub(crate) item: usize,
    pub(crate) start: u16,
    pub(crate) end: u16,
    pub(crate) block_start: f32,
    /// Whether a row the item spans is sized by its content or by the free
    /// space of the grid, rather than by lengths alone, so it can grow with
    /// the item.
    pub(crate) grows: bool,
}

/// Arena node implemented with a NodeData tagged union.
///
/// Kind-independent fields needed by paint, cascade, and layout (children and
/// the laid-out box) remain on Node; kind-specific fields reside in `NodeData`
/// variants. `kind` and `tag_name` are read through accessors
/// (`node.kind()`, `node.tag_name()`), and so is the laid-out box
/// ([`Node::layout`]); `children` remains public.
#[derive(Debug, Clone)]
pub struct Node {
    /// CSS display and position captured for this layout pass.
    box_properties: BoxProperties,
    /// How this box lays out its contents. Layout dispatch and the other
    /// consumers read this classification instead of re-deriving it from
    /// [`Self::display`] and the paragraph root flag.
    pub(crate) formatting_context: FormattingContext,
    /// Child arena indices (`usize` indices into `Document::nodes`).
    pub children: Vec<usize>,
    /// Arena index of the parent holding this node in its `children`, or
    /// `None` for the Document root and detached nodes.
    ///
    /// This is the O(1) backing store for [`crate::Document::parent_of`].
    /// Every tree mutation primitive in `document.rs` / `document/mutation.rs`
    /// (`append_*` / `attach_child` / `insert_child_before` /
    /// `detach_from_parent` / `reparent_children` / `retain_children` /
    /// `set_element_text_content` / `replace_children_from` /
    /// `from_logical_snapshot`) keeps it in sync with the parent's
    /// `children` list. It tracks only `children` edges, not a `<template>`
    /// element's `template_contents` slot (that host link is not a parent).
    ///
    /// Direct `children` pushes outside those primitives bypass this field.
    /// In-crate test setups that do so must also set `parent` (or use the
    /// primitives) to keep the invariant
    /// `parent_of(child) == Some(p)` iff `nodes[p].children.contains(&child)`.
    pub(crate) parent: Option<usize>,
    /// Per-node metadata bits (IS_IN_DOCUMENT, etc.); mutation is crate-private.
    pub(crate) flags: NodeFlags,
    /// Node kind and kind-specific fields (tagged union).
    pub(crate) data: NodeData,
    /// The `min-*` and `max-*` sizes of this box that are intrinsic sizing
    /// keywords, which Taffy's style cannot hold; layout resolves them to
    /// lengths when it lays the box out.
    /// Absent before layout and whenever all four dimensions are auto.
    content_limits: Option<Box<ContentLimits>>,
    /// The box this node was last laid out as. Other crates read it through
    /// [`Node::layout`] and cannot write it.
    ///
    /// Written through [`crate::layout::context::LayoutSession::store_layout`],
    /// which enforces the value range contract of [`BoxLayout`] (see
    /// [`crate::layout::sanitize::sanitize_taffy_layout`] for the reasoning
    /// and measurements).
    pub(crate) layout: BoxLayout,
    /// What layout records about the box of this node, allocated by the first
    /// write: a node that layout never writes to carries none.
    state: Option<Box<BoxState>>,
}

/// What the cascade's bridge and layout record on a [`Node`], but for the few
/// fields the node keeps itself: the laid-out box, which pagination moves for
/// text as well, the content limits, and the display and formatting context,
/// whose initial values depend on the node's kind.
///
/// A node reaches these fields through `Deref`. It holds none of them until
/// one is written: until then every read answers with the initial values, the
/// same for all nodes, so a parsed document that is never laid out, and a
/// node that layout has nothing to say about, cost only the tree fields.
/// Writing through the node allocates its state, even when the value written
/// is the initial one; code that visits every node to reset a field goes
/// through [`Node::written_state`] instead.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct BoxState {
    /// Computed line alignment used for the hypothetical inline static
    /// position of out-of-flow children in block flow.
    pub(crate) static_position_text_align: TextAlign,
    /// Computed `text-align-last`, which aligns the hypothetical line of an
    /// out-of-flow child that sits in an anonymous block of inline content.
    pub(crate) static_position_text_align_last: TextAlignLast,
    /// Computed `text-indent` and whether it is `hanging`, used for the
    /// hypothetical inline static position of out-of-flow children in block
    /// flow.
    pub(crate) static_position_text_indent: ComputedTextIndent,
    pub(crate) static_position_text_indent_hanging: bool,
    /// Computed `table-layout` for the table engine. No `taffy::Style`
    /// counterpart exists (taffy 0.12 has no table layout), so the keyword
    /// is carried here alongside [`Self::display`] and read by
    /// [`crate::layout::table`] (`Node::display` bridge precedent).
    pub(crate) table_layout: TableLayoutValue,
    /// Computed `border-collapse` for the table engine. Same `Node`-side
    /// carrying shape as [`Self::table_layout`] above (`border-collapse`
    /// is inherited — the value here is already the post-inheritance
    /// computed value, seed handling lives in raikiri-style).
    pub(crate) border_collapse: BorderCollapseValue,
    /// Computed border sides retained for collapsed-border conflict resolution.
    pub(crate) computed_border: Option<Sides<ComputedBorder>>,
    /// Border sides a collapsed-border table cell paints after conflict
    /// resolution (CSS 2.1 §17.6.2.1); `None` outside the collapsing model.
    pub(crate) collapsed_border: Option<Sides<ComputedBorder>>,
    /// Which side of a collapsed-border table cell paints each corner of its
    /// border; `None` outside the collapsing model.
    pub(crate) collapsed_corners: Option<crate::paint_rules::CollapsedCorners>,
    /// Computed `border-spacing` used by the separate-border table layout.
    pub(crate) border_spacing: ComputedBorderSpacing,
    /// Computed alignment used by the native table cell placement pass.
    pub(crate) table_vertical_align: VerticalAlign,
    /// Whether separate-border empty-cell rules suppress this cell's box.
    /// Recomputed by the style bridge before every layout pass.
    pub(crate) hides_empty_table_cell: bool,
    /// Whether this table row or row group has `visibility: collapse`, which
    /// removes its rows from the table (CSS Tables 3, "Visibility-collapse
    /// rendering"). Recomputed by the style bridge before every layout pass.
    pub(crate) collapses_table_rows: bool,
    /// Whether this table column or column group has `visibility: collapse`,
    /// which removes its columns from the table (CSS Tables 3,
    /// "Visibility-collapse rendering"). Recomputed by the style bridge
    /// before every layout pass.
    pub(crate) collapses_table_columns: bool,
    /// Whether this table cell spans a collapsed row, so its contents are
    /// clipped to its shrunken border box (CSS Tables 3,
    /// "Visibility-collapse cell rendering"). Set by table placement.
    pub(crate) clips_collapsed_table_span: bool,
    /// Computed caption position consumed by the native table layout.
    pub(crate) caption_side: CaptionSideValue,
    /// The table grid's border box within its wrapper, excluding captions.
    pub(crate) table_grid_box: Option<PaintRect>,
    /// The border box of the rendered legend of this `fieldset`, before any
    /// relative offset, within the fieldset's border box: the part of the
    /// block-start border it hides. Set by block layout.
    pub(crate) legend_cutout: Option<PaintRect>,
    /// First-row baseline relative to the table wrapper's border edge.
    pub(crate) table_first_baseline: Option<f32>,
    /// First baseline of a flex container from its border edge, as its last
    /// layout found it (CSS Flexbox 1 §8.5).
    pub(crate) flex_first_baseline: Option<f32>,
    /// First baseline a block child of a vertical inline formatting root
    /// exported, as an offset along the root's block axis from the block-start
    /// edge of the root's content box. The root records it when it places the
    /// child in normal flow.
    pub(crate) vertical_first_baseline: Option<f32>,
    /// First baseline of a box that its parent aligns by itself, as its last
    /// layout found it: an offset along the block axis of the box from its
    /// block-start border edge. A box in a writing mode orthogonal to its
    /// parent's exports no baseline to it, and one that
    /// [`Self::opposed_baseline_group`] holds back from the algorithm of its
    /// parent keeps its own: the parent reads this one to align the box by it.
    pub(crate) own_first_baseline: Option<f32>,
    /// First baseline the box handed to its parent in its last performed
    /// layout, as an offset from its block-start border edge along the block
    /// axis the parent's algorithm runs on, or `None` when it exported none. A
    /// grid container reads it from the item that gives the container its own
    /// baseline.
    pub(crate) exported_first_baseline: Option<f32>,
    /// Whether the box is an item of a vertical flex row or grid that aligns
    /// by a baseline against the block direction of its container, and so
    /// forms a baseline-sharing group of its own. The algorithm of the
    /// container places it as if it were aligned to the start of the block
    /// axis, and the container moves it to its group afterwards.
    pub(crate) opposed_baseline_group: bool,
    /// Computed `break-before` value consumed by column fragmentation.
    pub(crate) break_before: BreakBetween,
    /// Computed `break-after` value consumed by column fragmentation.
    pub(crate) break_after: BreakBetween,
    /// Computed context-specific constraints on breaks within this box.
    pub(crate) break_inside: BreakInside,
    /// Computed line minima for breaks inside this block's paragraph.
    pub(crate) paragraph_orphans: usize,
    /// Computed minimum lines retained after a paragraph break.
    pub(crate) paragraph_widows: usize,
    /// Whether column layout must restore an authored automatic inline size.
    pub(crate) multicol_auto_width: bool,
    /// Whether this inline SVG has a `viewBox` ratio only, and `auto` for both
    /// sides, so that its width is the room its parent offers (CSS Sizing 3,
    /// "stretch-fit") before the `min-*` and `max-*` sizes of both sides move
    /// it along the ratio. Recomputed by the style bridge before every layout
    /// pass.
    pub(crate) svg_width_follows_available: bool,
    /// Whether enabled before/after content must remain in one measured subtree.
    /// Recomputed by the style bridge before every layout pass.
    pub(crate) has_before_or_after_content: bool,
    /// The preferred aspect ratio that the computed `aspect-ratio` and the
    /// natural ratio of replaced content select. `None` when both the width
    /// and the height are definite. Recomputed by the style bridge before
    /// every layout pass.
    pub(crate) preferred_aspect_ratio: Option<f32>,
    /// The ratio the intrinsic keyword sizes of replaced content transfer
    /// along: the one the computed `aspect-ratio` and the natural ratio select,
    /// kept where `preferred_aspect_ratio` is `None` because both sizes are
    /// definite and sizing itself leaves the ratio out. `None` without a
    /// natural ratio. Recomputed by the style bridge before every layout pass.
    pub(crate) keyword_aspect_ratio: Option<f32>,
    /// Whether the preferred aspect ratio relates the content box sizes
    /// whatever the `box-sizing` is (CSS Box Sizing 4 §5.1): the ratio is the
    /// natural ratio of replaced content, including where a degenerate
    /// `<ratio>` falls back to it, or a `<ratio>` given with `auto`.
    /// Recomputed by the style bridge before every layout pass.
    pub(crate) ratio_in_content_box: bool,
    /// Whether this grid item with a preferred aspect ratio takes its width
    /// from the height its `align-self: stretch` gives it, its
    /// `justify-self` being `normal` (CSS Grid 1 §6.2). Before its area is
    /// known it contributes the height the ratio gives for the width of its
    /// column. Recomputed by the style bridge before every layout pass.
    pub(crate) ratio_width_follows_stretched_height: bool,
    /// Whether painting draws effects sized from the whole border box, such
    /// as background images, rounded corners or shadows. Recomputed by the
    /// style bridge before every layout pass.
    pub(crate) paints_whole_box_effects: bool,
    /// Whether the box fills its border box with a visible background color.
    /// Recomputed by the style bridge before every layout pass.
    pub(crate) paints_background_color: bool,
    /// Whether `box-decoration-break: clone` gives every fragment of this box
    /// its own block-start and block-end padding and border (CSS Fragmentation
    /// 3, 5.4). Recomputed by the style bridge before every layout pass.
    pub(crate) clones_box_decorations: bool,
    /// Whether the box has an effect that applies to the box as one image,
    /// such as a transform, a filter, opacity, a blend mode, a mask or a clip
    /// path, which pieces of the box painted one by one would each apply
    /// apart. Recomputed by the style bridge before every layout pass.
    pub(crate) paints_whole_box_group: bool,
    /// Presence only, for queries on a standalone node. Updated with the arena style.
    has_columns: bool,
    /// Whether this normal-flow block spans its owning column group.
    pub(crate) column_span_all: bool,
    /// Authored writing mode retained for layout features that need the logical axes.
    pub(crate) authored_writing_mode: Option<WritingMode>,
    /// Writing mode inherited through the current DOM at the last style bridge.
    pub(crate) used_writing_mode: WritingMode,
    /// Whether any inclusive ancestor declares a vertical writing mode.
    pub(crate) under_vertical_writing: bool,
    /// Whether the box is a multicol container or in the flow of one, at the
    /// last style bridge: the computed `multicol_flow` of an element, and the
    /// parent's value for other nodes.
    pub(crate) multicol_flow: bool,
    /// Whether the dominant baseline of this box's lines is the central
    /// baseline: a typographic vertical writing mode whose text is not set
    /// sideways (CSS Writing Modes 4 §4.2). Every other box uses the
    /// alphabetic baseline. Recomputed by the style bridge.
    pub(crate) central_baseline: bool,
    /// Whether this node has an authored logical `min-block-size` constraint
    /// paired with `break-inside: avoid`. The used value is bridged
    /// to Taffy's physical min-size fields, while fragmentation needs the
    /// provenance to avoid changing physical `min-height` behavior.
    pub(crate) has_logical_min_block_size: bool,
    /// Whether manual multicol placement replaced the relative block position.
    pub(crate) needs_relative_block_paint_offset: bool,
    /// Whether this box is the containing block of its absolutely
    /// positioned descendants through its `position` alone, with no
    /// transform, filter or containment that would make it the containing
    /// block of fixed boxes as well. Bridged from the cascade.
    pub(crate) contains_absolute_boxes: bool,
    /// Whether this box establishes a containing block for absolute boxes.
    pub(crate) claims_absolute_oof: bool,
    /// Whether this box establishes a containing block for fixed boxes.
    pub(crate) claims_fixed_oof: bool,
    /// Whether this box is `position: fixed`, which Taffy lays out as
    /// absolutely positioned.
    pub(crate) fixed_position: bool,
    /// The physical axes in which size containment sizes this box as if it
    /// had no content (CSS Containment 2 §3.1, §3.2).
    pub(crate) size_containment: Size<bool>,
    /// The `contain-intrinsic-width` and `contain-intrinsic-height` lengths of
    /// this box, which stand in for the size of its content in the axes of
    /// `size_containment` (CSS Box Sizing 4 §5). `None` is the keyword `none`.
    pub(crate) contain_intrinsic: Size<Option<f32>>,
    /// The `text-group-align` of this box (CSS Text 4), which makes it the
    /// root of a group of the lines in its block formatting context.
    pub(crate) text_group_align: shodo::style::TextGroupAlign,
    /// Computed CSS `order`; consumed only when this node is a flex/grid item.
    pub(crate) order: i32,
    // Keep standalone child traversal independent of the document arena.
    child_projection: Option<Box<ChildProjection>>,
    /// Per-node Taffy layout cache.
    pub(crate) cache: LayoutCache,
    /// Shodo paragraph state; set only on nodes flagged [`NodeFlags::IS_IFC_ROOT`].
    pub(crate) ifc: Option<Box<crate::layout::ifc::root::IfcRoot>>,
    /// The content-box height that percentages inside this box resolved
    /// against at its last final layout, as taffy's block algorithm derives
    /// it: `None` when that height was not definite.
    pub(crate) percent_basis_height: Option<f32>,
    /// The content-box width of this box at its last final layout when its
    /// container fixed it as definite or its own `width` gave it, `None`
    /// otherwise: the definite block size of a vertical box.
    pub(crate) percent_basis_width: Option<f32>,
    /// The border-box height the block flow of this box found for its content
    /// in its last layout, with its minimum and maximum applied: the height
    /// `auto` gives it, whatever height it was given. `None` for a box that
    /// block flow has not laid out.
    pub(crate) auto_block_size: Option<f32>,
}

/// Derived child order and placement, allocated only for containers that
/// reorder their children or report detailed grid layout.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChildProjection {
    /// Optional order-modified child view for the last style bridge. This is
    /// derived layout state, never a replacement for the DOM-order `children`.
    pub(crate) order_modified_children: Box<[usize]>,
    /// Taffy's resolved grid row start for each in-flow child, in source-view order.
    pub(crate) grid_item_row_starts: Box<[(usize, u16)]>,
    /// Resolved row spans and area starts, recorded and invalidated together
    /// with the row-start projection for pagination.
    pub(crate) grid_item_rows: Box<[GridItemRow]>,
    /// Resolved grid column count from Taffy's detailed layout information.
    pub(crate) grid_column_count: usize,
    /// Taffy's resolved grid column start for each in-flow child, written
    /// with `grid_item_row_starts` and read only for the children it lists.
    pub(crate) grid_item_column_starts: Box<[(usize, u16)]>,
    /// The size of the grid area of each in-flow child on the physical axes,
    /// written with `grid_item_row_starts` and read only for the children it
    /// lists: the containing block of a grid item and the basis of its
    /// percentages.
    pub(crate) grid_item_areas: Box<[(usize, Size<f32>)]>,
    /// The in-flow grid items whose block size depends on the size of the
    /// rows they span: a percentage height in an intrinsic or flexible row.
    /// They do not take part in baseline alignment (CSS Grid 1 §6.4).
    pub(crate) grid_items_without_baseline: Box<[usize]>,
}

impl BoxState {
    #[inline]
    pub(crate) fn child_projection(&self) -> &ChildProjection {
        static EMPTY: std::sync::LazyLock<ChildProjection> =
            std::sync::LazyLock::new(ChildProjection::default);
        match self.child_projection.as_deref() {
            Some(view) => view,
            None => &EMPTY,
        }
    }

    #[inline]
    pub(crate) fn ordered_children(&self) -> &[usize] {
        self.child_projection
            .as_ref()
            .map_or(&[], |view| &view.order_modified_children)
    }

    pub(crate) fn child_projection_mut(&mut self) -> &mut ChildProjection {
        self.child_projection.get_or_insert_default()
    }

    pub(crate) fn invalidate_grid_rows(&mut self) {
        let Some(view) = self.child_projection.as_deref_mut() else {
            return;
        };
        // Other placement data remains available until grid layout replaces it.
        view.grid_item_row_starts = Box::new([]);
        view.grid_item_rows = Box::new([]);
        view.grid_column_count = 0;
        if view.order_modified_children.is_empty()
            && view.grid_item_column_starts.is_empty()
            && view.grid_item_areas.is_empty()
            && view.grid_items_without_baseline.is_empty()
        {
            self.child_projection = None;
        }
    }

    /// The values every node starts from, before any cascade or layout.
    fn initial() -> Self {
        Self {
            static_position_text_align: TextAlign::Start,
            static_position_text_align_last: TextAlignLast::Auto,
            static_position_text_indent: ComputedTextIndent::Px(0.0),
            static_position_text_indent_hanging: false,
            table_layout: TableLayoutValue::Auto,
            table_vertical_align: VerticalAlign::Baseline,
            hides_empty_table_cell: false,
            collapses_table_rows: false,
            collapses_table_columns: false,
            clips_collapsed_table_span: false,
            caption_side: CaptionSideValue::Top,
            table_grid_box: None,
            legend_cutout: None,
            table_first_baseline: None,
            flex_first_baseline: None,
            vertical_first_baseline: None,
            own_first_baseline: None,
            exported_first_baseline: None,
            opposed_baseline_group: false,
            border_collapse: BorderCollapseValue::Separate,
            computed_border: None,
            collapsed_border: None,
            collapsed_corners: None,
            border_spacing: ComputedBorderSpacing {
                horizontal: raikiri_style::ComputedLength(0.0),
                vertical: raikiri_style::ComputedLength(0.0),
            },
            break_before: BreakBetween::Auto,
            break_after: BreakBetween::Auto,
            break_inside: BreakInside::Auto,
            paragraph_orphans: 2,
            paragraph_widows: 2,
            multicol_auto_width: true,
            svg_width_follows_available: false,
            has_before_or_after_content: false,
            preferred_aspect_ratio: None,
            keyword_aspect_ratio: None,
            ratio_in_content_box: false,
            ratio_width_follows_stretched_height: false,
            paints_whole_box_effects: false,
            paints_background_color: false,
            clones_box_decorations: false,
            paints_whole_box_group: false,
            has_columns: false,
            column_span_all: false,
            authored_writing_mode: None,
            used_writing_mode: WritingMode::HorizontalTb,
            under_vertical_writing: false,
            multicol_flow: false,
            central_baseline: false,
            has_logical_min_block_size: false,
            needs_relative_block_paint_offset: false,
            contains_absolute_boxes: false,
            claims_absolute_oof: false,
            claims_fixed_oof: false,
            fixed_position: false,
            size_containment: Size {
                width: false,
                height: false,
            },
            contain_intrinsic: Size {
                width: None,
                height: None,
            },
            text_group_align: shodo::style::TextGroupAlign::None,
            order: 0,
            child_projection: None,
            cache: LayoutCache::new(),
            ifc: None,
            percent_basis_height: None,
            percent_basis_width: None,
            auto_block_size: None,
        }
    }
}

/// Store a value in a field of a node unless the node reads that value
/// already. A plain assignment allocates the state of a node that holds none,
/// even to store the initial value; a pass that sets a field on every node
/// uses this so that a node layout has nothing to say about stays without.
macro_rules! set_unless_same {
    ($node:expr, $field:ident, $value:expr) => {{
        let value = $value;
        if $node.$field != value {
            $node.$field = value;
        }
    }};
}
pub(crate) use set_unless_same;

/// The initial state, shared by every node that has none of its own.
static INITIAL_BOX_STATE: std::sync::LazyLock<BoxState> =
    std::sync::LazyLock::new(BoxState::initial);

impl std::ops::Deref for Node {
    type Target = BoxState;

    fn deref(&self) -> &BoxState {
        match &self.state {
            Some(state) => state,
            None => &INITIAL_BOX_STATE,
        }
    }
}

impl std::ops::DerefMut for Node {
    fn deref_mut(&mut self) -> &mut BoxState {
        self.state
            .get_or_insert_with(|| Box::new(BoxState::initial()))
    }
}

impl Node {
    #[inline]
    pub(crate) fn content_limits(&self) -> ContentLimits {
        self.content_limits
            .as_deref()
            .copied()
            .unwrap_or(ContentLimits::NONE)
    }

    pub(crate) fn set_content_limits(&mut self, limits: ContentLimits) {
        if limits == ContentLimits::NONE {
            self.content_limits = None;
        } else if let Some(stored) = self.content_limits.as_deref_mut() {
            *stored = limits;
        } else {
            self.content_limits = Some(Box::new(limits));
        }
    }

    // The caller checks the actual display after the root has been blockified.
    pub(crate) fn is_non_atomic_inline_element(&self) -> bool {
        use crate::layout::ifc::projection::{ATOMIC_TAGS, REPLACED_BOX_TAGS};
        let tag = self.tag_name().unwrap_or("");
        !self.is_inline_svg_root()
            && !ATOMIC_TAGS.contains(&tag)
            && !REPLACED_BOX_TAGS.contains(&tag)
    }

    /// The box state of this node if layout has written one: for a reset,
    /// which has nothing to do on a node still at the initial values.
    pub(crate) fn written_state(&mut self) -> Option<&mut BoxState> {
        self.state.as_deref_mut()
    }

    /// Whether layout has written to this node.
    #[cfg(test)]
    pub(crate) fn has_box_state(&self) -> bool {
        self.state.is_some()
    }
}

/// The display a `<button>` with the computed `display` lays out as. Button
/// layout gives a button no table box: an inline-level table behaves as
/// `inline-block` and the other table displays as `flow-root` (HTML Standard
/// §15.5.13, "Button layout").
fn button_display(display: DisplayValue) -> DisplayValue {
    match display {
        DisplayValue::InlineTable => DisplayValue::InlineBlock,
        DisplayValue::Table
        | DisplayValue::TableRowGroup
        | DisplayValue::TableHeaderGroup
        | DisplayValue::TableFooterGroup
        | DisplayValue::TableRow
        | DisplayValue::TableColumnGroup
        | DisplayValue::TableColumn
        | DisplayValue::TableCell
        | DisplayValue::TableCaption => DisplayValue::FlowRoot,
        display => display,
    }
}

impl Node {
    /// The CSS display retained before lowering the box for Taffy.
    pub(crate) fn display(&self) -> DisplayValue {
        self.box_properties.display()
    }

    /// Borrow the identity captured for this layout pass.
    pub(crate) fn box_properties(&self) -> BoxPropertiesRef<'_> {
        self.box_properties.borrowed()
    }

    /// The computed CSS position, including distinctions Taffy does not retain.
    pub(crate) fn position(&self) -> &PositionValue {
        self.box_properties.position()
    }

    /// The display layout sees for this box, derived from its CSS identity.
    pub(crate) fn layout_display(&self) -> Display {
        self.box_properties.layout_display(
            self.has_columns || self.roots_block_context(),
            self.kind(),
            self.flags.contains(NodeFlags::IS_ROOT_ELEMENT),
        )
    }

    /// The position scheme layout sees for this box, derived from its CSS identity.
    pub(crate) fn layout_position(&self) -> Position {
        self.box_properties.layout_position()
    }

    /// Capture CSS box identity and keep the public backend-style export current.
    pub(crate) fn set_box_properties(&mut self, display: DisplayValue, position: PositionValue) {
        let display = if self.is_html_button() {
            button_display(display)
        } else {
            display
        };
        self.flags.set(
            NodeFlags::ROOTS_BLOCK_CONTEXT,
            display == DisplayValue::Block && self.is_html_fieldset(),
        );
        self.box_properties = BoxProperties::new(display, position);
        if self.flags.contains(NodeFlags::IS_ROOT_ELEMENT) {
            self.box_properties.blockify_root();
        }
    }

    /// Change the display of an engine-created box while retaining its position.
    pub(crate) fn set_display(&mut self, display: DisplayValue) {
        self.set_box_properties(display, self.position().clone());
    }

    /// Construct a node carrying `data`, with every other field at its
    /// pre-cascade, pre-layout default. Each `new_*` constructor delegates
    /// here so the defaults live in one place.
    fn with_data(data: NodeData) -> Self {
        let box_properties = if matches!(data, NodeData::Element(_)) {
            BoxProperties::new(DisplayValue::Block, PositionValue::Static)
        } else {
            BoxProperties::new(DisplayValue::Inline, PositionValue::Static)
        };
        Self {
            formatting_context: match data {
                NodeData::Element(_) => FormattingContext::from_layout_display(
                    box_properties.layout_display(false, NodeKind::Element, false),
                ),
                _ => FormattingContext::Text,
            },
            box_properties,
            children: Vec::new(),
            parent: None,
            flags: NodeFlags::IS_IN_DOCUMENT,
            data,
            content_limits: None,
            layout: BoxLayout::with_order(0),
            state: None,
        }
    }

    /// Construct the Document root node for arena index 0.
    pub(crate) fn new_document() -> Self {
        Self::with_data(NodeData::Document)
    }

    /// Construct an Element node with its tag name and inline_style.
    /// `namespace`, `attributes`, and `template_contents` start empty or None.
    /// At finish, the raikiri-html sink populates the first two through
    /// [`crate::Document::set_element_namespace`] and
    /// [`crate::Document::set_element_attributes`]. For `<template>` elements
    /// only, the sink eagerly populates `template_contents` in `create_element`
    /// through [`crate::Document::allocate_template_fragment_root`].
    pub(crate) fn new_element(tag: SmolStr, inline_style: Option<SmolStr>) -> Self {
        Self::with_data(NodeData::Element(Box::new(ElementData {
            tag_name: tag,
            inline_style,
            attributes: Vec::new(),
            extra: None,
        })))
    }

    /// Construct a Text node with its character data.
    pub(crate) fn new_text(text: SmolStr) -> Self {
        Self::new_text_content(text.into())
    }

    pub(crate) fn new_text_content(text: TextContent) -> Self {
        Self::with_data(NodeData::Text(TextData { text_content: text }))
    }

    /// Construct a Comment node with its character data.
    /// Its `IS_IN_DOCUMENT` bit starts true, but
    /// [`crate::Document::mark_in_document_flags`] always clears it in the step 2
    /// DFS. For blitz compatibility, comments are invisible in the flat tree;
    /// layout, paint, and cascade automatically skip them through the
    /// `is_in_document()` gate.
    pub(crate) fn new_comment(text: SmolStr) -> Self {
        Self::with_data(NodeData::Comment(text))
    }

    /// Construct a Processing instruction node with its target and data.
    /// As with Comment nodes, [`crate::Document::mark_in_document_flags`]
    /// clears its `IS_IN_DOCUMENT` bit.
    pub(crate) fn new_processing_instruction(target: SmolStr, data: SmolStr) -> Self {
        Self::with_data(NodeData::ProcessingInstruction { target, data })
    }

    /// Construct a Document fragment root. It is typically placed in the arena
    /// detached (without a parent) and used as the virtual root of `<template>`
    /// contents. Its `IS_IN_DOCUMENT` bit starts true, but
    /// `mark_in_document_flags` clears it because it is unreachable from the
    /// Document root.
    pub(crate) fn new_document_fragment() -> Self {
        Self::with_data(NodeData::DocumentFragment)
    }

    // ─── inherent accessor methods ─────────────────

    /// The box this node was last laid out as.
    ///
    /// Every `f32` of it is finite and within `[-1e7, 1e7]`, as [`BoxLayout`]
    /// documents, so a reader can add and compare these values without a
    /// guard of its own. The paint walker of raikiri-paint (which accumulates
    /// `location` down the tree) and the page-scene extraction of raikiri
    /// (which copies `location` and `size` into fragments) rely on exactly
    /// that: this contract is their only protection against non-finite
    /// geometry at the boundary between layout and painting.
    ///
    /// The layout engine is the only writer: the value cannot be changed from
    /// outside this crate.
    #[inline]
    pub fn layout(&self) -> &BoxLayout {
        &self.layout
    }

    /// Whether size containment (CSS Containment 2, 3.2) makes this box
    /// ignore its content for its height.
    #[inline]
    pub fn height_is_size_contained(&self) -> bool {
        self.size_containment.height
    }

    /// Return this Node's [`NodeKind`].
    ///
    /// Accessor replacement for the former `pub kind: NodeKind` field.
    /// Callers only need to change `node.kind` to `node.kind()`.
    #[inline]
    pub fn kind(&self) -> NodeKind {
        match &self.data {
            NodeData::Element(_) => NodeKind::Element,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Document => NodeKind::Document,
            NodeData::Comment(_) => NodeKind::Comment,
            NodeData::ProcessingInstruction { .. } => NodeKind::ProcessingInstruction,
            NodeData::DocumentFragment => NodeKind::DocumentFragment,
        }
    }

    /// Whether this block is laid out by the shodo inline engine.
    #[doc(hidden)]
    #[inline]
    pub fn is_ifc_root(&self) -> bool {
        self.flags.contains(NodeFlags::IS_IFC_ROOT)
    }

    /// Whether this node is inside a paragraph laid out by the shodo inline
    /// engine (a descendant of an ifc root that is not one of its boxes).
    #[doc(hidden)]
    #[inline]
    pub fn in_ifc_subtree(&self) -> bool {
        self.flags.contains(NodeFlags::IN_IFC_SUBTREE)
    }

    /// The border sides this table cell paints after collapsed-border
    /// conflict resolution, when its table uses `border-collapse: collapse`.
    #[doc(hidden)]
    pub fn collapsed_border(&self) -> Option<&Sides<ComputedBorder>> {
        self.collapsed_border.as_ref()
    }

    /// Which side paints each corner of this table cell's collapsed border,
    /// when its table uses `border-collapse: collapse`.
    #[doc(hidden)]
    pub fn collapsed_corners(&self) -> Option<crate::paint_rules::CollapsedCorners> {
        self.collapsed_corners
    }

    /// Whether this cell paints its collapsed borders centered on the edges
    /// of its box, half of each line outside it.
    #[doc(hidden)]
    pub fn centered_collapsed_borders(&self) -> bool {
        self.flags.contains(NodeFlags::CENTERED_COLLAPSED_BORDERS)
    }

    /// Whether this collapsing table paints its own border lines centered on
    /// its edge grid lines, with the outer half of the widest line of each
    /// edge as its used border.
    #[doc(hidden)]
    pub fn centered_collapsed_table(&self) -> bool {
        self.flags.contains(NodeFlags::CENTERED_COLLAPSED_TABLE)
    }

    /// Lines of the last performed layout of an ifc root, if any.
    #[doc(hidden)]
    pub fn ifc_lines(&self) -> Option<&[shodo::Line]> {
        self.ifc
            .as_ref()?
            .lines
            .as_ref()
            .map(|lines| lines.lines.as_slice())
    }

    /// Retained style and source of one fragment of a typographic inline.
    pub fn ifc_typographic_fragment(
        &self,
        box_id: usize,
        source_container: Option<usize>,
        source_owner: Option<usize>,
    ) -> Option<(&raikiri_style::ComputedValues, usize)> {
        #[cfg(test)]
        tests::record_typographic_probe();
        self.ifc
            .as_ref()?
            .typographic_fragment(box_id, source_container, source_owner)
            .map(|style| (&style.computed, style.source_owner))
    }

    /// Retained typographic style for the original owner of a glyph run.
    pub fn ifc_typographic_style_for_owner(
        &self,
        box_id: usize,
        owner: usize,
    ) -> Option<&raikiri_style::ComputedValues> {
        self.ifc
            .as_ref()?
            .typographic_owner(box_id, owner)
            .map(|style| &style.computed)
    }

    /// The `::first-letter` fragments of an ifc root in layout order: each
    /// fragment's typographic box, the owner of the letters it wraps (as in
    /// [`Self::ifc_typographic_style_for_owner`]) and its computed values.
    pub(crate) fn ifc_letter_fragments(
        &self,
    ) -> impl Iterator<Item = (usize, usize, &raikiri_style::ComputedValues)> {
        self.ifc
            .iter()
            .flat_map(|root| &root.letter_styles)
            .map(|style| (style.box_id, style.source_owner, &style.computed))
    }

    /// The values the inline element or generated box `id` of an ifc root has
    /// on the first formatted line of the root, which the `::first-line`
    /// around it gives, if one reaches the root.
    pub fn ifc_first_line_element_style(
        &self,
        id: usize,
    ) -> Option<&raikiri_style::ComputedValues> {
        self.ifc.as_ref()?.first_line_element_style(id)
    }

    /// The `::first-line` boxes with a text decoration whose decorations reach
    /// the first formatted line of an ifc root, outermost first. Each is
    /// paired with the id of the block it belongs to.
    pub fn ifc_first_line_decorating(&self) -> &[(usize, raikiri_style::ComputedValues)] {
        self.ifc
            .as_ref()
            .map_or(&[], |ifc| ifc.first_line_decorating())
    }

    /// The `::first-line` box whose background covers the first formatted
    /// line of an ifc root, paired with the id of the block it belongs to.
    pub fn ifc_first_line_background(&self) -> Option<&(usize, raikiri_style::ComputedValues)> {
        self.ifc.as_ref()?.first_line_background()
    }

    /// The inline-start and inline-end margins, in px, that the inline
    /// element or generated box `id` of an ifc root is laid out with, in its
    /// own direction, when a `::first-line` reaches the root.
    pub fn ifc_first_line_margins(&self, id: usize) -> (f32, f32) {
        self.ifc
            .as_ref()
            .map_or((0.0, 0.0), |root| root.first_line_margins(id))
    }

    /// Enclosing typographic pseudo box, when ancestor block letters nest.
    pub fn ifc_typographic_parent(&self, box_id: usize) -> Option<usize> {
        self.ifc.as_ref()?.typographic_parent(box_id)
    }

    /// The pieces of the block-level `::before` and `::after` boxes of an
    /// ifc root, in the root's content box with pagination's moves applied.
    /// Every box has at least one piece. Their inline pieces on the lines
    /// carry their text, not their boxes. A paragraph split into columns
    /// has none: its generated blocks are painted as their line pieces.
    ///
    /// The rectangles are physical. A vertical paragraph places its boxes on
    /// its own axes, along its lines, and they are mapped back to the page's
    /// axes here.
    #[doc(hidden)]
    pub fn ifc_generated_block_pieces(&self) -> Vec<crate::layout::GeneratedBlockPiece> {
        // Columns place their lines apart; their boxes stay on the lines.
        let Some((root, lines)) = self
            .ifc
            .as_ref()
            .filter(|root| root.multicol_fragments.is_none())
            .and_then(|root| Some((root, root.lines.as_ref()?)))
        else {
            return Vec::new();
        };
        let mut pieces: Vec<_> = lines
            .placed_blocks
            .iter()
            .flat_map(|placed| placed.pieces(&lines.lines, |index| lines.shift_of(index)))
            .collect();
        if root.writing_mode.is_vertical()
            && let Some(content_size) = self.ifc_physical_content_size()
        {
            // The boxes are placed from the inline start of the paragraph,
            // which is the bottom when its inline axis runs upwards.
            let direction = if root.rtl {
                shodo::geometry::Direction::Rtl
            } else {
                shodo::geometry::Direction::Ltr
            };
            let axes = crate::layout::ifc::geometry::IfcAxes::new(root.writing_mode, direction);
            let physical = |rect: crate::layout::BoxRect| {
                let rect = axes.rect(
                    content_size,
                    shodo::geometry::LogicalRect {
                        inline_start: rect.x,
                        block_start: rect.y,
                        inline_size: rect.width,
                        block_size: rect.height,
                    },
                );
                crate::layout::BoxRect {
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                }
            };
            for piece in &mut pieces {
                piece.border_box = physical(piece.border_box);
                piece.content_box = physical(piece.content_box);
                piece.joined_border_box = physical(piece.joined_border_box);
                piece.joined_content_box = physical(piece.joined_content_box);
            }
        }
        pieces
    }

    /// Whether a retained paragraph gives `node` a ruby annotation container box.
    #[doc(hidden)]
    pub fn ifc_has_ruby_annotation_container(&self, node: usize) -> bool {
        self.ifc
            .as_ref()
            .is_some_and(|root| root.ruby_containers.is_container(node))
    }

    /// Pieces of the inline elements of an ifc root on its lines, in the
    /// root's content box; `None` for a node without lines.
    #[doc(hidden)]
    pub fn ifc_inline_boxes(&self) -> Option<Vec<crate::layout::InlineBoxPiece>> {
        let root = self.ifc.as_ref()?;
        let lines = root.lines.as_ref()?;
        let mut content_size = self.ifc_physical_content_size()?;
        // Keep the existing line-local container for horizontal columns.
        if root.writing_mode == shodo::geometry::WritingMode::HorizontalTb {
            content_size.width = lines.width;
        }
        let mut pieces = crate::layout::ifc::inline_boxes::inline_box_pieces(
            &lines.lines,
            root.writing_mode,
            content_size,
            &root.ruby_containers,
            |id| {
                root.generated_boxes
                    .iter()
                    .find(|generated| generated.id == id)
                    .map(|generated| generated.edges(Some(lines.width)))
            },
        );
        // A first letter never retains paint boxes on a later formatted line.
        pieces.retain(|piece| {
            piece.line == 0
                || !crate::generated_content::generated_origin(piece.node)
                    .is_some_and(|(_, pseudo)| pseudo == raikiri_style::PseudoElem::FirstLetter)
        });
        // A typographic unit can be sliced around ordinary inline boxes.
        // Those slices retain one set of start/end edges across the unit.
        let mut starts = std::collections::HashSet::new();
        let mut ends = std::collections::HashSet::new();
        for piece in &mut pieces {
            if crate::generated_content::generated_origin(piece.node)
                .is_some_and(|(_, pseudo)| pseudo == raikiri_style::PseudoElem::FirstLetter)
            {
                piece.has_start_edge &= starts.insert(piece.node);
            }
        }
        for piece in pieces.iter_mut().rev() {
            if crate::generated_content::generated_origin(piece.node)
                .is_some_and(|(_, pseudo)| pseudo == raikiri_style::PseudoElem::FirstLetter)
            {
                piece.has_end_edge &= ends.insert(piece.node);
            }
        }
        // Lines moved by pagination carry their pieces with them.
        for piece in &mut pieces {
            let (dx, dy) = crate::layout::ifc::positioned_runs::block_shift(
                root.writing_mode,
                lines.shift_of(piece.line),
            );
            piece.border_box.x += dx;
            piece.content_box.x += dx;
            piece.border_box.y += dy;
            piece.content_box.y += dy;
        }
        Some(pieces)
    }

    /// Writing mode used by this root's last performed IFC layout.
    #[doc(hidden)]
    pub fn ifc_writing_mode(&self) -> Option<shodo::geometry::WritingMode> {
        let root = self.ifc.as_ref()?;
        root.lines.as_ref()?;
        Some(root.writing_mode)
    }

    /// Physical content-box size of this root's last performed IFC layout.
    #[doc(hidden)]
    pub fn ifc_physical_content_size(&self) -> Option<shodo::geometry::PhysicalSize> {
        self.ifc.as_ref()?.lines.as_ref()?;
        let layout = self.layout;
        Some(shodo::geometry::PhysicalSize {
            width: layout.content_box_width().max(0.0),
            height: layout.content_box_height().max(0.0),
        })
    }

    /// Paint offsets of the relatively positioned inline elements of an ifc
    /// root, by DOM node id; empty for any other node.
    #[doc(hidden)]
    pub fn ifc_relative_offsets(&self) -> &[(usize, (f32, f32))] {
        self.ifc
            .as_ref()
            .map_or(&[], |root| root.offsets.as_slice())
    }

    /// Whether layout gives this element no box of its own, so that its
    /// children take its place in the container: a `display: contents`
    /// element, or a plain block, or an inline box around blocks, that wraps a
    /// column spanner (CSS Multi-column Layout 1, 6.1).
    ///
    /// This is the display that layout used, which the cascade does not
    /// carry for the wrapper of a spanner: painters that read the cascade's
    /// `display` to find where boxes are ask this as well.
    #[doc(hidden)]
    pub fn generates_no_box(&self) -> bool {
        self.display() == DisplayValue::Contents
    }

    /// Whether layout lays this box out as a multi-column container. The
    /// column properties apply only to block containers (CSS Multi-column
    /// Layout 1, 2), so a flex, grid or table box with them is not one.
    #[doc(hidden)]
    pub fn is_multicol_container(&self) -> bool {
        self.has_columns
    }

    /// Line ranges of an ifc root's lines split across the columns of a
    /// multicol container, with the offset each range is drawn at: `x` from
    /// the content-box start, `y` the block offset its first line is drawn
    /// at. `None` when the lines are not split.
    #[doc(hidden)]
    pub fn ifc_multicol_fragments(&self) -> Option<&[MulticolTextFragment]> {
        self.ifc.as_ref()?.multicol_fragments.as_deref()
    }

    /// The column of its paragraph that a visit of this box through `fragment`
    /// draws, or `None` when the visit draws all of the paragraph.
    ///
    /// A column container that holds its own paragraph is placed in one
    /// column of its parent, as one box. The line ranges of its paragraph name
    /// the container's own columns and carry their own origins, so the column
    /// of that placement must not select among them.
    #[doc(hidden)]
    pub fn paragraph_column_of_fragment(
        &self,
        fragment: &crate::fragment::LayoutFragment,
    ) -> Option<usize> {
        let in_own_columns = self.has_columns
            && fragment.fragment_count == 1
            && fragment.line_start.is_none()
            && self.ifc.as_ref().is_some_and(|root| {
                root.multicol_fragments.is_some() && !root.multicol_fragment_origins_recorded
            });
        (!in_own_columns).then_some(fragment.fragmentainer)
    }

    /// Content width the lines of an ifc root were broken at, and their total
    /// height.
    #[doc(hidden)]
    pub fn ifc_size(&self) -> Option<(f32, f32)> {
        let lines = self.ifc.as_ref()?.lines.as_ref()?;
        let moved = lines.shifts.total();
        Some((lines.width, lines.height + moved))
    }

    /// How far pagination moved each line of an ifc root down, by line
    /// index: the lines after a block child that was moved to a later page.
    #[doc(hidden)]
    pub fn ifc_line_shifts(&self) -> Vec<f32> {
        self.ifc
            .as_ref()
            .and_then(|root| root.lines.as_ref())
            .map(|lines| {
                (0..lines.lines.len())
                    .map(|index| lines.shift_of(index))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Children of an ifc root that it lays out as boxes of their own
    /// (floats and atomic inlines), in document order. Empty for any other
    /// node.
    ///
    /// The parts of an anonymous table appear as the layout key of that table,
    /// which names no source node and has no computed style. The readers of
    /// source boxes use `Document::ifc_source_boxes`, which lists the parts
    /// instead.
    #[doc(hidden)]
    pub fn ifc_boxes(&self) -> Vec<usize> {
        self.ifc
            .as_ref()
            .map(|root| root.boxes.iter().map(|b| b.node).collect())
            .unwrap_or_default()
    }

    /// Whether manual column placement needs the relative block inset at paint time.
    #[doc(hidden)]
    pub fn needs_relative_block_paint_offset(&self) -> bool {
        self.needs_relative_block_paint_offset
    }

    /// Children in this node's layout and paint order.
    ///
    /// Flex and grid containers with non-zero item `order` use a derived stable
    /// projection. Other nodes return their DOM-order child slice unchanged.
    #[doc(hidden)]
    #[inline]
    pub fn layout_children(&self) -> &[usize] {
        if self.flags.contains(NodeFlags::IS_INLINE_SVG_ROOT)
            || self.flags.contains(NodeFlags::IS_IFC_ROOT)
        {
            return &[];
        }
        let ordered = self.ordered_children();
        if ordered.is_empty() {
            &self.children
        } else {
            ordered
        }
    }

    /// The used table grid border box relative to its wrapper origin.
    /// Captions occupy wrapper space outside this box.
    pub fn table_grid_box(&self) -> Option<PaintRect> {
        self.table_grid_box
    }

    /// Return tag_name for an Element, or `None` otherwise.
    ///
    /// Accessor replacement for the former `pub tag_name: Option<SmolStr>`
    /// field. It projects to `Option<&str>`, an internal SmolStr view with
    /// roughly the cost of a Copy.
    #[inline]
    pub fn tag_name(&self) -> Option<&str> {
        match &self.data {
            NodeData::Element(e) => Some(e.tag_name.as_str()),
            _ => None,
        }
    }

    /// Element namespace URI, or `None` for non-elements and the HTML namespace.
    #[inline]
    pub fn namespace_uri(&self) -> Option<&str> {
        match &self.data {
            NodeData::Element(element) => element.namespace.as_deref(),
            _ => None,
        }
    }

    /// Whether the node is an HTML `<button>`. Its `auto` inline size is the
    /// fit-content size even where it is block-level (HTML Standard §15.5.3),
    /// so it does not stretch to the room of its container.
    #[inline]
    pub(crate) fn is_html_button(&self) -> bool {
        self.tag_name() == Some("button") && self.namespace_uri().is_none()
    }

    /// Whether the node is a text entry control: a `<textarea>`, or an
    /// `<input>` that takes typed text (see [`crate::text_control`]). It is
    /// measured as a box of its natural size, whatever it holds, and like a
    /// button its `auto` inline size is that size where it is block-level
    /// too.
    #[inline]
    pub(crate) fn is_html_text_control(&self) -> bool {
        crate::text_control::text_control(self).is_some()
    }

    /// Whether the `auto` inline size of this box is its fit-content size
    /// where it is block-level too: a button or a text entry control.
    #[inline]
    pub(crate) fn fits_content_when_block_level(&self) -> bool {
        self.is_html_button() || self.is_html_text_control()
    }

    /// Whether this is an HTML `fieldset`.
    #[inline]
    pub(crate) fn is_html_fieldset(&self) -> bool {
        self.tag_name() == Some("fieldset") && self.namespace_uri().is_none()
    }

    /// Whether this box roots a block formatting context, as a block-level
    /// HTML `fieldset` (HTML Standard §15.5.12), a size query container or a
    /// block box with `column-span: all` (CSS Multi-column Layout 1, 6.1): it
    /// keeps clear of floats, holds its floats and does not collapse its
    /// margins with those of its children.
    #[inline]
    pub(crate) fn roots_block_context(&self) -> bool {
        self.flags.contains(NodeFlags::ROOTS_BLOCK_CONTEXT)
    }

    /// Return a null-namespace element attribute value, if present.
    ///
    /// The `style` attribute is stored separately from the ordinary attribute
    /// vector and is exposed here as the same raw value for consumers that need
    /// a small DOM-side resource hint (for example a replaced image `src`).
    /// Namespaced attributes (for example SVG `xlink:href`) are not visible
    /// here; use [`Node::attribute_ns`] for those.
    #[inline]
    pub fn attribute(&self, local: &str) -> Option<&str> {
        let NodeData::Element(element) = &self.data else {
            return None;
        };
        element.attribute(local)
    }

    /// The position of the no-namespace attribute `local` in the element's
    /// attribute list.
    pub(crate) fn attribute_position(&self, local: &str) -> Option<usize> {
        let NodeData::Element(element) = &self.data else {
            return None;
        };
        element.attribute_position(local)
    }

    /// Return a namespace-qualified element attribute value, if present.
    ///
    /// Lookup is by namespace URI and local name (DOM `getAttributeNS`
    /// semantics), not by prefix. For example SVG `xlink:href` is
    /// `namespace = "http://www.w3.org/1999/xlink"`, `local = "href"`.
    /// Matching is exact; unlike HTML null-namespace lookup, no ASCII
    /// case folding applies. The separate `style` slot is null-namespace
    /// only, so this always returns `None` for namespaced `style` lookups.
    /// Returns `None` for non-elements and when no such attribute exists.
    /// Renderer-neutral: the value is a plain string slice with no SVG or
    /// renderer types. See [`Node::attribute`] for null-namespace lookup and
    /// [`crate::Document::serialize_svg_subtree`] for whole-subtree XML
    /// source reconstruction.
    #[inline]
    pub fn attribute_ns(&self, namespace: &str, local: &str) -> Option<&str> {
        let NodeData::Element(element) = &self.data else {
            return None;
        };
        element.attribute_ns(namespace, local)
    }

    /// Whether this node belongs to an inline SVG source subtree.
    #[inline]
    pub fn is_inline_svg_content(&self) -> bool {
        self.flags.contains(NodeFlags::IN_INLINE_SVG_SUBTREE)
    }

    /// Whether this is the outermost inline SVG root.
    #[inline]
    pub fn is_inline_svg_root(&self) -> bool {
        self.flags.contains(NodeFlags::IS_INLINE_SVG_ROOT)
    }

    /// Return the raw character data for a text node.
    ///
    /// Buffered appends are joined on the first borrow; later borrows reuse
    /// that view until the text changes.
    ///
    /// Paint-side generated-content resolution uses this accessor while
    /// walking an element's descendant string value.
    #[inline]
    pub fn text_content(&self) -> Option<&str> {
        match &self.data {
            NodeData::Text(text) => Some(text.text_content.as_str()),
            _ => None,
        }
    }

    /// The bytes of data this node holds: the character data of a text,
    /// comment or processing instruction, or the attribute names and values
    /// of an element, its `style` attribute included.
    pub fn data_byte_len(&self) -> usize {
        match &self.data {
            NodeData::Element(element) => {
                element.inline_style.as_ref().map_or(0, |style| style.len())
                    + element
                        .attributes
                        .iter()
                        .map(|attr| attr.local.len() + attr.value.len())
                        .sum::<usize>()
            }
            NodeData::Text(text) => text.text_content.len(),
            NodeData::Comment(data) => data.len(),
            NodeData::ProcessingInstruction { target, data } => target.len() + data.len(),
            _ => 0,
        }
    }

    /// Resolved intrinsic size (px) for a replaced element, if
    /// [`crate::image_resolve::resolve_images`] has populated one for this
    /// node. `None` for non-`<img>` elements, unresolved images, and all
    /// non-element node kinds.
    pub(crate) fn image_intrinsic_size(&self) -> Option<(f32, f32)> {
        match &self.data {
            NodeData::Element(e) => e.image_intrinsic_size.map(|size| (size.width, size.height)),
            _ => None,
        }
    }

    /// Whether the natural width and height of this replaced element also give
    /// it a natural aspect ratio. Only an image has its ratio from its size: a
    /// canvas states its own, and an inline SVG root, an `<iframe>`, a
    /// `<video>` and an `<embed>` take the 300x150 default object size
    /// without one (CSS Images 3 §4.3), so a stated height does not give them
    /// a width.
    pub(crate) fn size_gives_ratio(&self) -> bool {
        self.tag_name() == Some("img")
    }

    /// For a single-line text control, the height of its line of text and the
    /// distance from the line's top to its baseline.
    pub(crate) fn text_control_line(&self) -> Option<(f32, f32)> {
        match &self.data {
            NodeData::Element(element) => element.text_control_line,
            _ => None,
        }
    }

    /// Full intrinsic box, including an optional natural aspect ratio.
    pub(crate) fn image_intrinsic_box(&self) -> Option<IntrinsicBox> {
        match &self.data {
            NodeData::Element(element) => element.image_intrinsic_size,
            _ => None,
        }
    }

    /// Return whether this node generates no box (`display: none`).
    ///
    /// Paint uses this predicate to skip display:none subtrees. Treating size 0
    /// as a proxy would silently drop legitimate zero-size elements with
    /// overflow: visible. The style field remains crate-private; only the
    /// minimal boolean predicate needed by paint is public (gradual exposure).
    #[inline]
    pub fn is_display_none(&self) -> bool {
        self.formatting_context == FormattingContext::None
    }

    /// Return whether a `text-overflow` ellipsis removed this atomic inline
    /// from its line (CSS Overflow 3 §5.1). Paint skips its subtree, as for
    /// [`Self::is_display_none`].
    #[inline]
    pub fn is_hidden_by_text_overflow(&self) -> bool {
        self.flags.contains(NodeFlags::HIDDEN_BY_TEXT_OVERFLOW)
    }

    /// Return whether this Node belongs to the flat tree.
    #[inline]
    pub fn is_in_document(&self) -> bool {
        self.flags.contains(NodeFlags::IS_IN_DOCUMENT)
    }

    /// Arena index of a `<template>` element's contents fragment root.
    /// Returns `None` for non-Elements or if the fragment root was not wired.
    ///
    /// The html5ever `TreeSink::get_template_contents` implementation consumes
    /// this through the sink.
    /// This read-side accessor corresponds to the blitz
    /// `blitz-dom::node::element::ElementData::template_contents` field.
    #[inline]
    pub fn template_contents(&self) -> Option<usize> {
        match &self.data {
            NodeData::Element(e) => e.template_contents,
            _ => None,
        }
    }

    /// Identify "non-rendered" elements in the HTML namespace (metadata
    /// content, raw text containers, and ruby parenthesis fallbacks), which
    /// HTML hides whatever their content. Layout and paint skip them through
    /// [`Self::is_unrendered_html_element`], which also reads their display.
    ///
    /// Covered elements (HTML LS §15.3.1 "Hidden elements",
    /// <https://html.spec.whatwg.org/multipage/rendering.html#hidden-elements>):
    /// `<head>`, `<title>`, `<meta>`, `<link>`, `<base>`, `<noscript>`,
    /// `<script>`, `<style>`, `<template>`,
    /// `<datalist>` (§4.10.8,
    /// <https://html.spec.whatwg.org/multipage/form-elements.html#the-datalist-element>),
    /// `<noembed>` / `<noframes>` (§13.2 RAWTEXT parsing), and `<rp>` (§4.5.12
    /// ruby parenthesis fallback, directly covered by `display: none` in the
    /// §15.3.1 hidden-elements rule). The ruby CSS in §15.3.4 "Phrasing content"
    /// also defines only `ruby { display: ruby }` and
    /// `rt { display: ruby-text }`; it does not make rp visible, even in a UA
    /// that supports ruby. Returns true only for the default HTML namespace
    /// (`Node.namespace == None`) or explicit XHTML namespace
    /// (`"http://www.w3.org/1999/xhtml"`). Same-named elements in SVG or MathML
    /// return false: rendering SVG `<style>` and `<script>` is the SVG renderer's
    /// responsibility, outside the HTML paint filter.
    ///
    /// The §15.3.1 hidden-elements rule also lists `<area>`, `<basefont>`, and
    /// `<param>`. They ordinarily have no child content (`<area>` is void,
    /// `<basefont>` is obsolete-void, and `<param>` acts like an attribute inside
    /// an object), so they offer no content leak path and are omitted here.
    ///
    /// Author or user CSS can override hiding by UA CSS
    /// (`style { display: none }`, etc.; HTML LS §15.3.1), and browsers then
    /// render the element and its text. Callers that ask whether an element
    /// renders use [`Self::is_unrendered_html_element`] or
    /// [`Self::hides_contents_whatever_display`] instead.
    ///
    /// # Non-goals
    ///
    /// - Filtering the `[hidden]` and `inert` attributes is outside this
    ///   predicate's scope (planned for the cascade path behind
    ///   `is_display_none()`).
    /// - The `is_in_document() == false` gate already skips a `<template>`
    ///   element's detached contents, but this predicate includes the element
    ///   itself for defense in depth (both gates fail closed independently).
    #[inline]
    pub fn is_non_rendered_html_element(&self) -> bool {
        let NodeData::Element(e) = &self.data else {
            return false;
        };
        // Namespace check: only the HTML default (None) or explicit XHTML applies.
        // Same-named SVG / MathML elements use their own rendering paths.
        match e.namespace.as_deref() {
            None => {}
            Some("http://www.w3.org/1999/xhtml") => {}
            _ => return false,
        }
        // html5ever has already lowercased HTML tag names (QualName.local).
        // Ordering: keep the original arms first and group the four arms added
        // for §15.3.1 coverage last, preserving the existing style while making
        // the origin of the additions clear.
        matches!(
            e.tag_name.as_str(),
            "head"
                | "title"
                | "meta"
                | "link"
                | "base"
                | "noscript"
                | "script"
                | "style"
                | "template"
                // Added to complete §15.3.1 coverage:
                | "datalist"
                | "noembed"
                | "noframes"
                | "rp"
        )
    }

    /// Whether layout and paint skip this element and its subtree: a hidden
    /// HTML element (see [`Self::is_non_rendered_html_element`]) that keeps
    /// the user agent `display: none`, or whose contents never render.
    ///
    /// HTML LS §15.3.1 hides most of these elements with a user agent rule,
    /// which author style overrides: an author `display` on `head`, `title`,
    /// `meta`, `link`, `base`, `script`, `style`, `datalist`, `noframes` or
    /// `rp` renders the element and its contents, as browsers do. The
    /// contents of `template`, of `noscript` (scripting counts as enabled)
    /// and of `noembed` (plugin content counts as supported) never render.
    ///
    /// The display read here is the one the style bridge copied from the
    /// cascade onto the node, so callers ask after the cascade ran.
    #[inline]
    pub fn is_unrendered_html_element(&self) -> bool {
        (self.is_non_rendered_html_element() && self.display() == DisplayValue::None)
            || self.hides_contents_whatever_display()
    }

    /// Whether this is a hidden HTML element whose contents never render,
    /// whatever its display: `template`, `noscript` (scripting counts as
    /// enabled) and `noembed` (plugin content counts as supported). See
    /// [`Self::is_unrendered_html_element`] for the hidden elements that an
    /// author `display` renders.
    #[inline]
    pub fn hides_contents_whatever_display(&self) -> bool {
        self.is_non_rendered_html_element()
            && matches!(self.tag_name(), Some("template" | "noscript" | "noembed"))
    }

    /// Explicitly overwrite the [`NodeFlags::IS_IN_DOCUMENT`] bit (crate-private).
    ///
    /// Used by `Document::mark_in_document_flags`, the single-pass DFS called
    /// from sink.finish().
    #[inline]
    pub(crate) fn set_in_document(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_IN_DOCUMENT, v);
    }

    pub(crate) fn set_inline_svg_content(&mut self, v: bool) {
        self.flags.set(NodeFlags::IN_INLINE_SVG_SUBTREE, v);
    }

    pub(crate) fn set_inline_svg_root(&mut self, v: bool) {
        self.flags.set(NodeFlags::IS_INLINE_SVG_ROOT, v);
    }
}

pub(crate) mod arena;

#[cfg(test)]
mod tests;

/// A gap between two columns of a row of columns of a multicol container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RowColumnGap {
    /// The physical x of the middle of the gap, from the border box of the
    /// container's box that holds the row.
    pub(crate) middle: f32,
    /// The top of the row in that box.
    pub(crate) top: f32,
    /// The block size of the row.
    pub(crate) length: f32,
    /// The fragmentainer of that box.
    pub(crate) fragmentainer: usize,
    /// Whether the columns before and after the gap hold content.
    pub(crate) occupied: (bool, bool),
    /// The physical x extents of the columns before and after the gap.
    pub(crate) columns: [(f32, f32); 2],
}
