//! Document arena — Vec-backed node arena that implements raikiri-traits::Dom
//! (in `dom_impl.rs`). Taffy layout traits are implemented by `LayoutSession`.
//!
//! # Flat tree membership contract
//!
//! Every tree mutation primitive (`append_*` / `attach_child` /
//! `insert_child_before` / `detach_from_parent` / `reparent_children` /
//! `retain_children` / `set_element_namespace` for svg elements) sets
//! [`Document::flags_dirty`] to `true`. Callers observing `Node::is_in_document()`
//! must call [`Document::mark_in_document_flags`] before observation to
//! resynchronize the bit. `mark_in_document_flags` is an O(1) no-op when
//! `!flags_dirty`, so repeated calls are safe.
//!
//! Auto-sync entry:
//! - `raikiri-html::sink::finish()` calls it at the parse observation boundary.
//! - `raikiri-dom::layout_single_page()` calls it at the layout/paint observation boundary.
//!
//! Manual-sync required:
//! - `raikiri-style::cascade()` takes `&D: Dom` and cannot mutate it, so the
//!   caller must perform synchronization. Consumers that call cascade directly
//!   get automatic synchronization only during parsing and must explicitly
//!   call `mark_in_document_flags()` after post-parse mutations.

use smol_str::SmolStr;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use raikiri_layout_geometry::Point;
use raikiri_traits::{QuirksMode, StylesheetKind};

use crate::fragment::FragmentTree;
use crate::node::{
    Attr, CanvasBitmap, CanvasBitmapError, ElementData, Node, NodeData, TextContent,
};

#[derive(Debug)]
struct WindowSourceIds {
    continuation: bool,
    source: Vec<usize>,
    local: HashMap<usize, usize>,
}

#[derive(Clone, Copy, Debug)]
/// Positioning input retained when pagination changes the containing block.
pub(crate) struct OofPlacement {
    /// The candidate after it reached its final containing block.
    pub(crate) candidate: crate::layout::protocol::OofCandidate,
    /// The containing block's local positioning geometry.
    pub(crate) area: crate::layout::protocol::OofPositioningArea,
    /// The computed owner-local origin, before static-owner corrections.
    pub(crate) offset: Point<f32>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OofCoordinate {
    pub(crate) owner: usize,
    pub(crate) static_owner: usize,
    pub(crate) follow_static_x: bool,
    pub(crate) follow_static_y: bool,
    pub(crate) initial_owner_origin: Option<Point<f32>>,
    pub(crate) initial_static_origin: Option<Point<f32>>,
    pub(crate) placement: Option<OofPlacement>,
}

pub(crate) mod ancestors;
mod base_url;
mod mutation;
mod named_elements;
mod parser_snapshot;
mod stylesheet_source;
mod tree_changes;
pub use base_url::BaseUrlVersion;
pub use mutation::DomMutationError;
pub use named_elements::NamedElementVersion;
pub use stylesheet_source::StylesheetVersion;

const XHTML_NAMESPACE_URI: &str = "http://www.w3.org/1999/xhtml";
const MATHML_NAMESPACE_URI: &str = "http://www.w3.org/1998/Math/MathML";
const SVG_NAMESPACE_URI: &str = "http://www.w3.org/2000/svg";
// A WPT pair can hold one sidecar beside the other document and its paint blob.
// Capping each side at 32 MiB keeps these three canvas buffers at 96 MiB total.
const MAX_DOCUMENT_CANVAS_BITMAP_BYTES: usize = 32 * 1024 * 1024;

/// Width and height of an HTML `<canvas>` whose `width` or `height` content
/// attribute is missing or unparsable (HTML Standard §4.12.5).
#[doc(hidden)]
pub const DEFAULT_CANVAS_SIZE: (u32, u32) = (300, 150);
// Bound all size variants retained beyond the source cache's current raster.
const MAX_DOCUMENT_LIST_MARKER_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

fn is_xml_name_start(ch: char) -> bool {
    matches!(
        ch,
        ':' | 'A'..='Z'
            | '_'
            | 'a'..='z'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}'
    )
}

fn is_xml_name_char(ch: char) -> bool {
    is_xml_name_start(ch)
        || matches!(
            ch,
            '0'..='9' | '-' | '.' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'
        )
}

fn is_valid_xml_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(is_xml_name_start) && chars.all(is_xml_name_char)
}

/// Whether `ch` may not appear in a DOM attribute local name or namespace
/// prefix: ASCII whitespace, U+0000 NULL, `/` and `>`.
fn is_dom_name_breaker(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\u{C}' | '\r' | ' ' | '\0' | '/' | '>')
}

/// DOM "valid namespace prefix"
/// <https://dom.spec.whatwg.org/#valid-namespace-prefix>: non-empty, with
/// no ASCII whitespace, NULL, `/` or `>`.
#[doc(hidden)]
pub fn is_valid_namespace_prefix(prefix: &str) -> bool {
    !prefix.is_empty() && !prefix.chars().any(is_dom_name_breaker)
}

/// DOM "valid attribute local name"
/// <https://dom.spec.whatwg.org/#valid-attribute-local-name>: a valid
/// namespace prefix that also has no `=`.
#[doc(hidden)]
pub fn is_valid_attribute_local_name(name: &str) -> bool {
    is_valid_namespace_prefix(name) && !name.contains('=')
}

/// DOM "valid element local name"
/// <https://dom.spec.whatwg.org/#valid-element-local-name>. A name that
/// starts with an ASCII letter only excludes the characters a valid
/// namespace prefix excludes. Any other name must start with `:`, `_` or a
/// non-ASCII code point and continue with ASCII alphanumerics, `-`, `.`,
/// `:`, `_` or non-ASCII code points.
#[doc(hidden)]
pub fn is_valid_element_local_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => !chars.any(is_dom_name_breaker),
        Some(first) if matches!(first, ':' | '_') || !first.is_ascii() => chars.all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | ':' | '_') || !ch.is_ascii()
        }),
        _ => false,
    }
}

/// The prefix HTML fragment serialization writes before an element's local
/// name. HTML "serializing HTML fragments" uses the local name for HTML,
/// MathML and SVG elements and the qualified name for any other namespace.
fn serialized_element_prefix(element: &ElementData) -> Option<&str> {
    match element.namespace.as_deref() {
        None | Some(XHTML_NAMESPACE_URI | MATHML_NAMESPACE_URI | SVG_NAMESPACE_URI) => None,
        Some(_) => element.prefix.as_deref(),
    }
}

fn push_html_element_name(output: &mut String, prefix: Option<&str>, local: &str) {
    if let Some(prefix) = prefix {
        output.push_str(prefix);
        output.push(':');
    }
    output.push_str(local);
}

fn qualified_name(prefix: Option<&str>, local: &str) -> String {
    prefix.map_or_else(|| local.to_owned(), |prefix| format!("{prefix}:{local}"))
}

fn push_xml_escaped(output: &mut String, value: &str, attribute: bool) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' if attribute => output.push_str("&quot;"),
            '\'' if attribute => output.push_str("&apos;"),
            '\n' if attribute => output.push_str("&#xA;"),
            '\r' if attribute => output.push_str("&#xD;"),
            '\t' if attribute => output.push_str("&#x9;"),
            character => output.push(character),
        }
    }
}

fn is_html_raw_text_element(namespace: Option<&str>, tag_name: &str) -> bool {
    namespace.is_none_or(|namespace| namespace == XHTML_NAMESPACE_URI)
        && [
            "script",
            "style",
            "xmp",
            "iframe",
            "noembed",
            "noframes",
            "plaintext",
            "noscript",
        ]
        .iter()
        .any(|tag| tag_name.eq_ignore_ascii_case(tag))
}

// Each document rebuilds its own capacity cache after cloning. Shared buffers
// are charged in full, and a copy-on-write can change only the writer's capacity.
#[derive(Debug)]
struct CanvasBitmapByteCount(Option<usize>);

impl Clone for CanvasBitmapByteCount {
    fn clone(&self) -> Self {
        Self(None)
    }
}

// Key images within one element by pseudo side and content index.
// Extraction shares the complete set for each retained element.
type ElementImages = HashMap<(bool, usize), PreparedImage>;

/// A decoded image retained before layout: an image marker or an image of
/// generated content.
#[derive(Debug, Clone)]
struct PreparedImage {
    url: url::Url,
    pixels: std::sync::Arc<raikiri_traits::DecodedImage>,
    size: raikiri_traits::ImageRasterSize,
    /// Where the pixels are drawn, relative to the image box's origin: the
    /// whole box, or the `object-fit` rectangle of an image that replaces
    /// its pseudo-element. Drawing is clipped to the box.
    object: raikiri_traits::PaintRect,
    /// The raster size the pixels were requested at.
    raster: raikiri_traits::ImageRasterSize,
}

/// DOM Document (root plus a Vec-backed node arena).
///
/// `nodes` is flat storage keyed by arena indices. Index 0 is the virtual
/// Document root. The usual raikiri-html parse path appends the HTML `<html>`
/// element at index 1 or later, as a child of root index 0.
#[derive(Debug, Clone)]
pub struct Document {
    tree_changes: tree_changes::TreeChanges,
    named_elements: named_elements::Tracker,
    base_url_inputs: base_url::Tracker,
    stylesheet_revision: stylesheet_source::Tracker,
    stylesheet_sources: HashMap<usize, std::sync::Arc<str>>,
    window_source_ids: Option<Arc<WindowSourceIds>>,
    pub(crate) window_columns: Option<crate::layout::table::WindowColumns>,
    pub(crate) table_objects: crate::layout::table::anonymous::TableObjects,
    pub(crate) page_projection: crate::page_projection::PageProjection,
    pub(crate) inline_svg_cache: crate::inline_svg_cache::InlineSvgCache,
    pub(crate) nodes: crate::node::arena::NodeArena,
    /// Accepted parent marker gaps and the first lines they moved.
    pub(crate) outside_marker_leading: crate::layout::ifc::outside_marker::LeadingStore,
    /// The style facts pagination reads, by layout key, while it runs on
    /// transposed axes (see `LayoutSession::block_axis`); empty otherwise.
    pub(crate) pagination_block_styles: Vec<crate::layout::block_axis_style::BlockAxisStyle>,
    /// Deferred local offsets retained only during the pagination candidate walk.
    pub(crate) normal_block_shifts: Option<Box<crate::layout::NormalBlockShifts>>,
    pub(crate) box_style_data: crate::layout::box_style_data::BoxStyleStore,
    pub(crate) layout_cache_context: crate::layout::cache_context::LayoutCacheContext,
    pub(crate) resolved_image_urls: std::collections::HashMap<usize, (String, url::Url)>,
    /// URLs a script host selected for `<img>` elements, with the `src`
    /// each was selected for; see [`Document::select_image_url`].
    pub(crate) selected_image_urls: std::collections::HashMap<usize, (String, url::Url)>,
    /// The element a script focused; see [`Document::focused_element`].
    pub(crate) focused: Option<usize>,
    /// Whether the focused element was focused with `focusVisible: false`,
    /// so it does not indicate focus; see [`Document::set_focus_visible`].
    pub(crate) focus_hidden: bool,
    canvas_bitmap_bytes: CanvasBitmapByteCount,
    /// Decoded marker images retained for both sizing and painting.
    list_marker_images: std::collections::HashMap<usize, PreparedImage>,
    /// Decoded images of `::before` and `::after` content, by element,
    /// whether the pseudo-element is `::after`, and the index of the image
    /// among the images of its `content` list.
    content_images: HashMap<usize, Arc<ElementImages>>,
    /// Decoded `shape-outside` images of floats and their natural
    /// dimensions, by element.
    shape_images: HashMap<
        usize,
        (
            Arc<raikiri_traits::DecodedImage>,
            raikiri_traits::ImageIntrinsicSize,
        ),
    >,
    /// The natural dimensions of the images that page-margin boxes show with
    /// `content: url()`, by authored URL; see
    /// [`Document::prepare_margin_box_images`]. Margin boxes are laid out per
    /// page after the document, so the table outlives the preparation of the
    /// other generated images.
    pub(crate) margin_box_images:
        std::collections::HashMap<String, raikiri_traits::ImageIntrinsicSize>,
    /// Legacy owned counter snapshots, cached for explicit callers of
    /// [`Document::shared_counter_snapshots`] by the element cascade's
    /// [`CascadeResult::element_generation`]. Tree mutations clear it;
    /// built-in rendering uses the independent compact cache below.
    ///
    /// [`CascadeResult::element_generation`]: raikiri_style::CascadeResult::element_generation
    pub(crate) counter_snapshot_cache:
        std::sync::OnceLock<(u64, crate::target::SharedCounterSnapshots)>,
    /// Compact counters shared by built-in layout, projection and paint.
    /// The legacy owned cache above remains independently budgeted.
    pub(crate) compact_counter_snapshot_cache:
        std::sync::OnceLock<(u64, crate::target::SharedCompactCounterSnapshots)>,
    /// Arena index of the Document root (normally 0, stored explicitly to
    /// accommodate unusual future cases such as detaching the root).
    pub(crate) root: usize,
    /// Layout cache dirty flag. Any tree mutation sets it; the next
    /// `compute_child_layout` lazily clears every node cache and resets it.
    /// O(1) cost per mutation plus O(N) per layout batch gives amortized
    /// O(1) invalidation.
    pub(crate) layout_dirty: bool,
    /// The boxes the last paged layout gave clearance at a forced page
    /// break. A pass that clears another set dirties the layout cache,
    /// since the change bypasses the cascade.
    pub(crate) forced_break_clearance: Vec<usize>,
    /// The blocks of a paragraph laid out by the inline engine whose
    /// following lines the last paged layout started below the floats
    /// before them, for a forced page break between the block and the
    /// lines. Sorted, like `forced_break_clearance`, and dirties the layout
    /// cache the same way when it changes.
    pub(crate) forced_break_line_clearance: Vec<usize>,
    /// The boxes right after a float that starts a page, which the last
    /// paged layout cleared the floats before that float for, but not the
    /// float itself. Sorted, like `forced_break_clearance`, and dirties the
    /// layout cache the same way when it changes.
    pub(crate) forced_break_float_floor: Vec<usize>,
    /// The blocks of a paragraph laid out by the inline engine that end with
    /// a float that starts a page, whose following lines the last paged
    /// layout started below the floats before that float, but not below the
    /// float itself. Sorted, and dirties the layout cache the same way.
    pub(crate) forced_break_line_float_floor: Vec<usize>,
    /// The floats right before text whose page type differs from the box
    /// before them, which the last paged layout took to break the page
    /// before them, as the text after them does. Sorted, and dirties the
    /// layout cache the same way.
    pub(crate) named_break_floats: Vec<usize>,
    /// The boxes where a change of page type that no box or text of the
    /// page flow takes forces a page break before (`true`) or after
    /// (`false`) them: in the flow of a float, and before generated
    /// `::after` text, as the last paged layout found them. Sorted, and dirties the layout cache the same
    /// way.
    pub(crate) page_name_breaks: Vec<(usize, bool)>,
    /// Page values and forced breaks that paged layout gives clearance by in
    /// place of the cascade's, for a relayout whose cascade drops them.
    pub(crate) clearance_breaks: Option<crate::page_projection::continuation::ClearanceBreaks>,
    /// Inline-engine state; `None` until fonts are set or the first layout
    /// takes the installed fonts.
    pub(crate) ifc: Option<crate::layout::ifc::root::IfcState>,
    /// Measures `line-height: normal` in the fonts of `ifc` for the
    /// cascades of this document; `None` until fonts are set, when the
    /// cascades measure in the installed fonts the first layout takes.
    normal_line_height: Option<raikiri_style::NormalLineHeightSource>,
    /// Cascade generation used by the most recent successful layout. Resolved
    /// order projections and Grid row placements are valid only for this run.
    pub(crate) layout_cascade_generation: Option<u64>,
    /// Whether the most recent layout was paginated, whose pages keep paint
    /// state derived from the cascade.
    pub(crate) layout_paged: bool,
    /// Width and height of the page area of the most recent layout: the
    /// containing block of fixed boxes, and the initial containing block
    /// orthogonal flows size against; `None` before any layout.
    pub(crate) fixed_page_area: Option<(f32, f32)>,
    /// For each fixed box placed at its static position along the block
    /// axis, where the page that holds that position begins in the flow,
    /// when that is not the first page. Set by the most recent paged layout.
    pub(crate) fixed_static_page_origins: HashMap<usize, f32>,
    /// The offset of each sticky box that the most recent layout found to
    /// move, which the painter applies (see [`crate::layout::sticky`]).
    pub(crate) sticky_offsets: HashMap<usize, (f32, f32)>,
    /// The content-box heights that the children of the root element and of
    /// the body resolve percentages against when the quirks mode fill quirks
    /// apply to them (see [`mod@crate::layout::quirks_fill`]), keyed by the
    /// parent's index.
    pub(crate) quirks_percentage_height_bases: Vec<(usize, f32)>,
    /// The fill of a body whose margins collapse with its children's, which
    /// block layout applies once it knows them.
    pub(crate) quirks_body_fill: Option<crate::layout::quirks_fill::BodyFill>,
    /// Whether the quirks mode fill quirks are left out, as they are in the
    /// copy that measures a running element: its root element and body are
    /// as tall as the element, not the measuring page.
    pub(crate) skips_quirks_fill: bool,
    /// The geometry owner and static-position source for each laid-out OOF box.
    pub(crate) oof_coordinates: HashMap<usize, OofCoordinate>,
    /// A forced line break the inline engine inserts before byte `offset`
    /// of text node `text`, so a relayout at another width starts a line
    /// exactly where a page began in an earlier layout.
    pub(crate) continuation_break: Option<(usize, u32)>,
    /// A box that starts a page in a relayout, and the offset below the top
    /// of the page that an earlier layout had it at. The box keeps the margin
    /// above it when that offset is its block-start margin, as after a
    /// forced break, though the relayout breaks before it without one.
    pub(crate) continuation_margin: Option<(usize, f32)>,
    /// The display of the elements a relayout lays out as `display: none`
    /// (see [`Document::skip_layout`]), by node id. Counters still see the
    /// elements with these displays.
    pub(crate) skipped_displays:
        std::collections::HashMap<usize, raikiri_style::property::DisplayValue>,
    /// For a relayout that resumes at a page start, the boxes crossing that
    /// start in an earlier layout (see [`Document::continue_fragments`]).
    /// `None` for any other layout.
    pub(crate) earlier_fragments: Option<
        std::collections::HashMap<
            raikiri_traits::NodeId,
            crate::page_projection::continuation::CrossingBox,
        >,
    >,
    /// Fragments that boxes have on pages after the projected ones, which
    /// another layout lays out (see [`Document::continue_fragments_after`]).
    pub(crate) later_fragments: std::collections::HashMap<raikiri_traits::NodeId, u32>,
    /// Dirty flag for the IS_IN_DOCUMENT bit. Any tree mutation primitive
    /// (append_* / attach_child / insert_child_before / detach_from_parent /
    /// reparent_children / retain_children) sets it. Observation APIs
    /// (cascade / paint / extract) must call
    /// [`Document::mark_in_document_flags`] before trusting the bit, forcing a
    /// dirty check and lazy recomputation.
    ///
    /// The current parse-only path calls `sink.finish()` explicitly, so this
    /// is handled there. For paths that build a Document with manual `append_*`
    /// calls (raikiri-dom tests, raikiri-paint hello-world setup, and a future
    /// mutation runtime), this flag is essential to correctness.
    pub(crate) flags_dirty: bool,
    /// Stylesheets associated with the Document.
    /// Parsing is deferred to the cascade phase.
    /// Call order determines cascade source_order within each kind.
    stylesheets: Vec<(Cow<'static, str>, StylesheetKind)>,
    /// Fragments emitted by the active multicol strategy for this layout pass.
    pub(crate) fragment_tree: FragmentTree,
    /// A bridge has installed columns since the last clearing of the
    /// per-node results. A later bridge may remove the style before that
    /// clearing, so only the page pipeline consumes this flag.
    pub(crate) may_have_column_results: bool,
    /// Column rules retained from final placements, relative to each owner.
    pub(crate) column_rules:
        std::collections::BTreeMap<usize, Vec<crate::gap_decorations::GapRuleRect>>,
    /// HTML5 quirks mode for this whole document. Default
    /// [`QuirksMode::NoQuirks`] (matching the type's own `#[default]`) for
    /// `Document`s built by hand (raikiri-dom unit tests, raikiri-paint
    /// hello-world setup). raikiri-html's parse sink calls
    /// [`Document::set_quirks_mode`] with the html5ever-detected value
    /// before handing the `Document` off, so parsed documents carry their
    /// real value. Read back via [`Document::quirks_mode`] and by
    /// `impl raikiri_style::StyleDom for Document`'s `quirks_mode()`
    /// override (`dom_impl.rs`), which converts it to
    /// `raikiri_style::StyleQuirksMode` for cascade's id/class
    /// case-folding (CSS Selectors L4).
    quirks_mode: QuirksMode,
    /// The output whose fragmentation layout follows where browsers differ
    /// between printing and showing on screen (see
    /// [`Document::set_fragmentation_media`]).
    fragmentation_media: raikiri_style::MediaType,
    /// The counters at the targets of `target-counter()` and
    /// `target-counters()` (see [`Document::set_target_values`]).
    target_values: Option<std::sync::Arc<crate::TargetValues>>,
    /// The document base URL (HTML §2.4.1), against which paint resolves
    /// the relative `url()` values left in computed values, such as those
    /// of a `style` attribute.
    base_url: Option<url::Url>,
}

impl Document {
    /// Lay text out with the fonts of `fonts`.
    ///
    /// `fonts` is the font layer the inline engine looks families up in, for
    /// example one built from bundled fonts, or a document layer of
    /// `@font-face` faces over a shared layer
    /// (`build_inline_document_fonts`). Without this call, the first
    /// layout uses the installed fonts (`system_font_collection`).
    pub fn set_font_collection(&mut self, fonts: shodo::font::FontCollection) {
        self.set_font_collection_with_limits(fonts, shodo::limits::Limits::default());
    }

    /// [`Document::set_font_collection`] with explicit resource limits for
    /// the inline engine.
    #[doc(hidden)]
    pub fn set_font_collection_with_limits(
        &mut self,
        fonts: shodo::font::FontCollection,
        limits: shodo::limits::Limits,
    ) {
        self.normal_line_height = Some(crate::normal_line_height::EngineNormalLineHeight::source(
            fonts.clone(),
        ));
        let mut state = crate::layout::ifc::root::IfcState::new(fonts, limits);
        // A browser flush can install the same fonts again. The paragraphs
        // themselves check both font generations before reuse.
        if let Some(previous) = &mut self.ifc
            && previous.screen.is_some()
            && previous.limits == state.limits
            && previous.fonts.layer_handle().id() == state.fonts.layer_handle().id()
        {
            state.screen = previous.screen.take();
        }
        self.ifc = Some(state);
        self.layout_dirty = true;
        self.oof_coordinates.clear();
        self.fixed_static_page_origins.clear();
    }

    /// The measurer of `line-height: normal` in the fonts this document lays
    /// text out with: those set with [`Document::set_font_collection`], or
    /// else the installed fonts its first layout takes. Every cascade of the
    /// document uses it unless its options carry another, so `1lh` under
    /// `line-height: normal` matches the height of a `normal` line.
    ///
    /// Without fonts set, each call returns a new measurer with its own
    /// cache, which lives as long as the cascade holding it.
    pub fn normal_line_height(&self) -> raikiri_style::NormalLineHeightSource {
        self.normal_line_height.clone().unwrap_or_else(|| {
            crate::normal_line_height::EngineNormalLineHeight::source(
                crate::fonts::system_font_collection(),
            )
        })
    }

    /// Metrics of a font of the inline engine, at `size`. `None` before the
    /// document has fonts.
    #[doc(hidden)]
    pub fn ifc_font_metrics(
        &self,
        font: shodo::font::FontId,
        size: f32,
    ) -> Option<shodo::font::FontMetrics> {
        self.ifc
            .as_ref()
            .map(|state| state.fonts.metrics(font, size))
    }

    /// Whether the document has fonts for the inline engine: they were set,
    /// or a layout took the installed fonts.
    pub fn has_font_collection(&self) -> bool {
        self.ifc.is_some()
    }

    /// The fonts the document lays text out with, `@font-face` faces
    /// included, once it has them (see [`Self::has_font_collection`]).
    pub fn font_collection(&self) -> Option<&shodo::font::FontCollection> {
        self.ifc.as_ref().map(|state| &state.fonts)
    }

    /// Where the page that holds the static position of the fixed box
    /// `node_id` begins in the flow, when the box is placed at its static
    /// position along the block axis and that position lies past the first
    /// page of the most recent paged layout. Such a box is drawn from that
    /// page on, at the same place on each (Chromium).
    #[doc(hidden)]
    pub fn fixed_static_page_origin(&self, node_id: usize) -> Option<f32> {
        self.fixed_static_page_origins.get(&node_id).copied()
    }

    /// How far the most recent layout found the sticky box `node_id` to move
    /// from where it laid the box out; `(0, 0)` for any other box.
    #[doc(hidden)]
    pub fn sticky_offset(&self, node_id: usize) -> (f32, f32) {
        self.sticky_offsets
            .get(&node_id)
            .copied()
            .unwrap_or((0.0, 0.0))
    }

    /// Width of the page area the most recent layout was made in, or `None`
    /// before any layout.
    #[doc(hidden)]
    pub fn laid_out_page_area_width(&self) -> Option<f32> {
        self.fixed_page_area.map(|(width, _)| width)
    }

    /// Lower the cap shared by retained layout fragments and break-flow or
    /// page-projection work. A value above the current cap is ignored, so the
    /// built-in bound can only tighten.
    #[doc(hidden)]
    pub fn lower_layout_fragment_limit(&mut self, limit: usize) {
        self.fragment_tree.limit = self.fragment_tree.limit.min(limit);
    }

    /// Paragraphs are built on several threads when a layout pass has at
    /// least `threshold` of them and [`Document::set_ifc_parallel_build`]
    /// allowed it. No effect without the inline engine.
    #[doc(hidden)]
    pub fn set_ifc_parallel_threshold(&mut self, threshold: usize) {
        if let Some(state) = self.ifc.as_mut() {
            state.parallel_threshold = threshold;
        }
    }

    /// Allow building paragraphs on several threads. The paragraphs are the
    /// same as when built in sequence, whatever the font collection. On by
    /// default; no effect without the inline engine.
    #[doc(hidden)]
    pub fn set_ifc_parallel_build(&mut self, allowed: bool) {
        if let Some(state) = self.ifc.as_mut() {
            state.parallel_build = allowed;
        }
    }

    /// Keep the paragraphs a layout pass builds, so that a later pass over
    /// the same document and cascade breaks their lines again instead of
    /// shaping them anew. Passes that lay the document out again at other
    /// page sizes use this; any mutation of the document drops the kept
    /// paragraphs, and so does turning this off. A cascade changed in place
    /// keeps its generation, so it must not be passed to a later pass while
    /// this is on. Off by default; no effect without the inline engine.
    /// Single-page layout also checks individual text inputs across cascades.
    /// Turning retention off drops any such saved inputs as well.
    #[doc(hidden)]
    pub fn set_ifc_retain_paragraphs(&mut self, retain: bool) {
        if let Some(state) = self.ifc.as_mut() {
            state.retain_paragraphs = retain;
            if !retain {
                state.retained = None;
                state.screen = None;
            }
        }
    }

    /// Drop the paragraphs kept by [`Document::set_ifc_retain_paragraphs`]:
    /// what they were built from has changed.
    pub(crate) fn drop_retained_paragraphs(&mut self) {
        if let Some(state) = self.ifc.as_mut() {
            state.retained = None;
            state.window_paragraphs = None;
        }
    }

    /// Whether paragraphs may be built on several threads (`false` without
    /// the inline engine).
    #[doc(hidden)]
    pub fn ifc_parallel_build(&self) -> bool {
        self.ifc.as_ref().is_some_and(|state| state.parallel_build)
    }

    /// How the paragraphs of the last layout pass were built; `None` before
    /// the first pass or without the inline engine.
    #[doc(hidden)]
    pub fn ifc_last_build(&self) -> Option<crate::IfcBuildMode> {
        self.ifc.as_ref().and_then(|state| state.last_build)
    }

    /// Construct a new Document with a Document node at arena index 0.
    pub fn new() -> Self {
        let mut nodes = Vec::with_capacity(16);
        nodes.push(Node::new_document());
        Self {
            tree_changes: Default::default(),
            named_elements: Default::default(),
            base_url_inputs: Default::default(),
            stylesheet_revision: Default::default(),
            stylesheet_sources: HashMap::new(),
            window_source_ids: None,
            window_columns: None,
            table_objects: crate::layout::table::anonymous::TableObjects::default(),
            page_projection: crate::page_projection::PageProjection::default(),
            inline_svg_cache: Default::default(),
            nodes: nodes.into(),
            pagination_block_styles: Vec::new(),
            normal_block_shifts: None,
            box_style_data: Default::default(),
            layout_cache_context: Default::default(),
            resolved_image_urls: Default::default(),
            selected_image_urls: Default::default(),
            focused: None,
            focus_hidden: false,
            canvas_bitmap_bytes: CanvasBitmapByteCount(Some(0)),
            list_marker_images: Default::default(),
            outside_marker_leading: Default::default(),
            content_images: Default::default(),
            shape_images: Default::default(),
            margin_box_images: Default::default(),
            counter_snapshot_cache: std::sync::OnceLock::new(),
            compact_counter_snapshot_cache: std::sync::OnceLock::new(),
            root: 0,
            layout_dirty: false,
            forced_break_clearance: Vec::new(),
            forced_break_line_clearance: Vec::new(),
            forced_break_float_floor: Vec::new(),
            forced_break_line_float_floor: Vec::new(),
            named_break_floats: Vec::new(),
            page_name_breaks: Vec::new(),
            clearance_breaks: None,
            ifc: None,
            normal_line_height: None,
            layout_cascade_generation: None,
            layout_paged: false,
            fixed_page_area: None,
            fixed_static_page_origins: HashMap::new(),
            sticky_offsets: HashMap::new(),
            quirks_percentage_height_bases: Vec::new(),
            quirks_body_fill: None,
            skips_quirks_fill: false,
            oof_coordinates: Default::default(),
            continuation_break: None,
            continuation_margin: None,
            skipped_displays: Default::default(),
            earlier_fragments: None,
            later_fragments: Default::default(),
            // Node::new_document() sets IS_IN_DOCUMENT=true on the initial root,
            // consistent with an attached root. There are no templates or
            // detached nodes yet, so the flag is not dirty.
            flags_dirty: false,
            stylesheets: Vec::new(),
            fragment_tree: FragmentTree::default(),
            may_have_column_results: false,
            column_rules: std::collections::BTreeMap::new(),
            quirks_mode: QuirksMode::default(),
            fragmentation_media: raikiri_style::MediaType::Print,
            target_values: None,
            base_url: None,
        }
    }

    /// Create an HTML element without attaching it to a parent.
    pub fn create_detached_element(&mut self, tag: &str) -> Result<usize, String> {
        if !is_valid_element_local_name(tag) {
            return Err(format!("invalid HTML element name: {tag:?}"));
        }
        Ok(self.append_element(None, tag, None::<&str>))
    }

    /// Add an Element node to the arena. If `parent` is `Some(idx)`, append it
    /// to that node's children. With `None`, it remains detached (for a fragment
    /// unattached to the tree, or for later attachment).
    ///
    /// Pass the raw HTML `style="..."` attribute string as `inline_style`
    /// (`None` means no attribute). raikiri-style::cascade consumes it.
    ///
    /// # Contract
    ///
    /// This method sets [`flags_dirty`](Self#structfield.flags_dirty) to `true`.
    /// Callers observing `Node::is_in_document()` (raikiri-style::cascade /
    /// raikiri-dom::layout_single_page / raikiri-paint::paint_single_page) must
    /// call [`mark_in_document_flags`](Self::mark_in_document_flags) after a
    /// mutation batch to resynchronize the bit. `layout_single_page` does this
    /// automatically on entry, so consumers of only the layout/paint pipeline
    /// need no explicit call. Direct cascade callers must synchronize explicitly.
    ///
    /// Returns: the arena index of the added node.
    ///
    /// The node carries no layout style of its own: layout reads the
    /// computed values the cascade produces from the tag, the attributes and
    /// `inline_style`.
    pub fn append_element(
        &mut self,
        parent: Option<usize>,
        tag: impl Into<SmolStr>,
        inline_style: Option<impl Into<SmolStr>>,
    ) -> usize {
        let id = self.nodes.len();
        self.nodes
            .push(Node::new_element(tag.into(), inline_style.map(Into::into)));
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
            self.nodes[id].parent = Some(p);
            self.note_tree_change(id);
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        id
    }

    /// Add a Text node to the arena as a child of `parent` (which is required;
    /// text nodes are always attached).
    ///
    /// Returns: the arena index of the added node.
    pub fn append_text(&mut self, parent: usize, text: impl Into<SmolStr>) -> usize {
        self.append_text_content(parent, text.into().into())
    }

    fn append_text_content(&mut self, parent: usize, text: TextContent) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node::new_text_content(text));
        self.nodes[parent].children.push(id);
        self.nodes[id].parent = Some(parent);
        self.note_tree_change(id);
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        id
    }

    /// Append character data, merging it into the parent's adjacent final text
    /// node when possible. HTML token streams may split one logical character
    /// run into several callbacks; coalescing those callbacks preserves the
    /// inline formatting run without changing the ordinary [`Document::append_text`]
    /// mutation primitive.
    pub fn append_text_coalesced(&mut self, parent: usize, text: impl Into<SmolStr>) -> usize {
        let text = text.into();
        if let Some(&last) = self.nodes[parent].children.last()
            && let NodeData::Text(data) = &mut self.nodes[last].data
        {
            data.text_content.append(text.as_str());
            self.reset_stylesheet_source(parent);
            self.invalidate_layout_cache();
            self.flags_dirty = true;
            return last;
        }
        self.append_text(parent, text)
    }

    /// Insert character data before `before`, merging it into the text node
    /// directly preceding `before` when there is one.
    ///
    /// The positional counterpart of [`Document::append_text_coalesced`]: the
    /// HTML tree builder's "insert a character" step appends to an adjacent
    /// Text node at the insertion point (for example when foster parenting
    /// text in front of a table) instead of creating one node per callback.
    /// `before` must be a child of `parent`.
    pub fn insert_text_before_coalesced(
        &mut self,
        parent: usize,
        before: usize,
        text: impl Into<SmolStr>,
    ) -> usize {
        let text = text.into();
        let kids = &self.nodes[parent].children;
        let previous = kids
            .iter()
            .rposition(|&c| c == before)
            .and_then(|pos| pos.checked_sub(1))
            .map(|pos| kids[pos]);
        if let Some(previous) = previous
            && let NodeData::Text(data) = &mut self.nodes[previous].data
        {
            data.text_content.append(text.as_str());
            self.reset_stylesheet_source(parent);
            self.invalidate_layout_cache();
            self.flags_dirty = true;
            return previous;
        }
        let id = self.append_text(parent, text);
        self.detach_from_parent(id);
        self.insert_child_before(parent, before, id);
        id
    }

    /// Add a Comment node to the arena.
    ///
    /// If `parent` is `Some(idx)`, append it to that node's children. With
    /// `None`, it remains detached, matching html5ever's `TreeSink::create_comment`
    /// primitive: html5ever creates a detached comment and later calls
    /// `append(parent, AppendNode(c))`.
    ///
    /// # Flat tree semantics
    ///
    /// A Comment has `NodeKind::Comment`, not `NodeKind::Element`, so the Element
    /// gate automatically skips it during cascade, paint, and stylesheet extraction.
    /// Also, [`Document::mark_in_document_flags`] clears `IS_IN_DOCUMENT` for
    /// Comment and PI variants, removing them from the Taffy layout tree through
    /// its is_in_document filter. These two gates replaced the old
    /// `strip_non_element_stubs` (physical removal from arena children Vec),
    /// which was removed from the raikiri-html sink.
    ///
    /// Returns: the arena index of the added node.
    pub fn append_comment(&mut self, parent: Option<usize>, text: impl Into<SmolStr>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node::new_comment(text.into()));
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
            self.nodes[id].parent = Some(p);
            self.note_tree_change(id);
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        id
    }

    /// Add a processing instruction node to the arena.
    ///
    /// `parent` has the same semantics as for Comment (Some attaches it; None
    /// leaves it detached). It rarely occurs in HTML but is a valid NodeType
    /// in XML / XHTML (WHATWG DOM §4).
    ///
    /// Flat tree semantics: the same as Comment. The Element gate skips it
    /// during cascade / paint / extraction, and clearing `IS_IN_DOCUMENT`
    /// removes it from Taffy as well.
    ///
    /// Returns: the arena index of the added node.
    pub fn append_processing_instruction(
        &mut self,
        parent: Option<usize>,
        target: impl Into<SmolStr>,
        data: impl Into<SmolStr>,
    ) -> usize {
        let id = self.nodes.len();
        self.nodes
            .push(Node::new_processing_instruction(target.into(), data.into()));
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
            self.nodes[id].parent = Some(p);
            self.note_tree_change(id);
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        id
    }

    /// Attach an existing detached node as the final child of `parent`.
    ///
    /// Primitive for html5ever's `TreeSink::append(parent, AppendNode(child))`.
    /// `child` must already exist in the arena. If it belongs to another parent,
    /// detach it first with [`Document::detach_from_parent`]; raikiri-dom does not
    /// detach it automatically to prevent duplicate placement in the tree.
    ///
    /// # Fragment-aware semantics (WHATWG DOM §4.2.3 Mutation algorithms)
    ///
    /// If `child` is the `NodeData::DocumentFragment` variant, the fragment
    /// node itself is not appended to `parent.children`. Instead, all its
    /// children move to the end of the parent's children, leaving the fragment
    /// empty. This follows insert algorithm steps 1 + 4.1 + 7.2: step 1 takes
    /// the fragment's children as the nodes to insert, step 4.1 drains them,
    /// and step 7.2 appends them to the parent's children. The spec defines
    /// append as "pre-insert node into parent before null", so this method takes
    /// the referenceChild = null branch (step 7.2). The non-null positional
    /// splice in step 7.3 belongs to [`Document::insert_child_before`]. This is
    /// spec-conformant DocumentFragment insertion: the fragment itself remains
    /// an unrendered virtual container.
    ///
    /// Element / Text / Comment / PI / Document nodes are appended directly,
    /// preserving the previous behavior. At runtime, html5ever uses fragments
    /// only as parents returned by `get_template_contents`, never as children.
    /// This branch serves consumers that drive raikiri-dom directly (tests and
    /// a future DOM Mutation API).
    ///
    /// # Panics
    ///
    /// - `parent` or `child` is outside the arena (`nodes[..]` indexing).
    /// - `parent == child` (equivalent to a spec HierarchyRequestError) is not
    ///   currently detected. It does not arise in the current implementation;
    ///   a future spec-conformant mutation API should check and raise it.
    pub fn attach_child(&mut self, parent: usize, child: usize) {
        // Fragment-aware branch: WHATWG DOM insert algorithm steps 1 + 4.1 + 7.2
        // (§4.2.3 Mutation algorithms) has the same effect: exclude the fragment
        // itself from parent.children and move its children to the parent's end.
        // This is the tail-append counterpart of insert_child_before's splice.
        if matches!(self.nodes[child].data, NodeData::DocumentFragment) {
            // Only the children move into the parent (see contract test (c)).
            let moved = std::mem::take(&mut self.nodes[child].children);
            self.nodes[parent].children.extend(moved.iter().copied());
            for moved_child in moved {
                if let Some(node) = self.nodes.get_mut(moved_child) {
                    node.parent = Some(parent);
                    self.note_tree_change(moved_child);
                }
            }
        } else {
            self.nodes[parent].children.push(child);
            if let Some(node) = self.nodes.get_mut(child) {
                node.parent = Some(parent);
                self.note_tree_change(child);
            }
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
    }

    /// Append a detached or already-connected child to `parent` using DOM
    /// move semantics, delegating to [`Document::pre_insert`] with
    /// `before = None` (DOM §4.2.3 "pre-insert node into parent before
    /// null").
    ///
    /// Kept as a thin `String`-erroring wrapper for existing callers; new
    /// code should call [`Document::pre_insert`] directly to distinguish
    /// [`DomMutationError::HierarchyRequest`] from
    /// [`DomMutationError::NotFound`].
    pub fn append_child(&mut self, parent: usize, child: usize) -> Result<(), String> {
        self.pre_insert(parent, child, None)
            .map_err(|err| match err {
                DomMutationError::HierarchyRequest(message)
                | DomMutationError::NotFound(message) => message,
            })
    }

    /// Insert `child` immediately before `before` in `parent`'s children array.
    ///
    /// html5ever `TreeSink::append_before_sibling(sibling, AppendNode(child))`
    /// and foster parenting use this primitive. If `before` is not a child of
    /// `parent`, append at the end (defensive; the TreeSink contract rules this out).
    ///
    /// # Fragment-aware semantics (WHATWG DOM §4.2.3 Mutation algorithms)
    ///
    /// If `child` is the `NodeData::DocumentFragment` variant, the fragment
    /// node itself is not inserted into `parent.children`. Instead, its children
    /// are spliced in source order at `before`, leaving the fragment empty.
    /// This follows insert algorithm steps 1 + 4.1 + 7.3: step 1 takes the
    /// fragment's children as the nodes to insert, step 4.1 drains them, and
    /// step 7.3 splices them at the referenceChild index. Step 7.2 handles a
    /// null referenceChild (tail append); this method handles the non-null
    /// branch in step 7.3. This is spec-conformant DocumentFragment insertion:
    /// the fragment itself remains an unrendered virtual container.
    ///
    /// Element / Text / Comment / PI / Document nodes are inserted directly,
    /// preserving the previous behavior. At runtime, html5ever never passes a
    /// fragment as `append_before_sibling`'s new_node: fragments occur only as
    /// parents returned by `get_template_contents`. This branch serves direct
    /// raikiri-dom consumers (tests and a future DOM Mutation API). It also
    /// resolves a previously observed asymmetry with [`Document::attach_child`].
    pub fn insert_child_before(&mut self, parent: usize, before: usize, child: usize) {
        // Fragment-aware branch: WHATWG DOM insert algorithm steps 1 + 4.1 + 7.3
        // (§4.2.3 Mutation algorithms) has the same effect: exclude the fragment
        // itself from parent.children and splice its children in source order at
        // `before`. This is the positional counterpart of attach_child's append.
        if matches!(self.nodes[child].data, NodeData::DocumentFragment) {
            let moved = std::mem::take(&mut self.nodes[child].children);
            let kids = &mut self.nodes[parent].children;
            let pos = kids.iter().rposition(|&c| c == before).unwrap_or_else(|| {
                // The html5ever TreeSink contract rules this out. Panic on a
                // contract violation in dev/test; fall back to append in release.
                debug_assert!(
                    false,
                    "insert_child_before: `before` ({before}) not a child of parent ({parent})"
                );
                kids.len()
            });
            // Vec::splice(pos..pos, moved) inserts at pos in one pass without
            // removing anything. It completes with O(n+k) allocation.
            kids.splice(pos..pos, moved.iter().copied());
            for moved_child in moved {
                if let Some(node) = self.nodes.get_mut(moved_child) {
                    node.parent = Some(parent);
                    self.note_tree_change(moved_child);
                }
            }
        } else {
            let kids = &mut self.nodes[parent].children;
            if let Some(pos) = kids.iter().rposition(|&c| c == before) {
                kids.insert(pos, child);
            } else {
                // The html5ever TreeSink contract rules this out. Panic on a
                // contract violation in dev/test; use the specified tail-append
                // fallback in release.
                debug_assert!(
                    false,
                    "insert_child_before: `before` ({before}) not a child of parent ({parent})"
                );
                kids.push(child);
            }
            if let Some(node) = self.nodes.get_mut(child) {
                node.parent = Some(parent);
                self.note_tree_change(child);
            }
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
    }

    /// Return the arena index of the parent holding `child`. Return `None` for
    /// the root (index 0), an unattached node, or an out-of-range `child`.
    ///
    /// O(1) via the per-node parent pointer kept in sync by every tree
    /// mutation primitive. The pointer tracks only `children` edges, not a
    /// `<template>` element's `template_contents` slot (that host link is not
    /// a parent, so a contents fragment root still reports `None`).
    pub fn parent_of(&self, child: usize) -> Option<usize> {
        self.nodes.layout_node(child)?.parent
    }

    /// Iterate over the ancestors of `node`, nearest first, not including
    /// `node` itself. Follows [`Self::parent_of`], so the walk stops at the
    /// root, at an unattached subtree's top, and at a `<template>` contents
    /// fragment root.
    pub fn ancestors(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent_of(node), move |&id| self.parent_of(id))
    }

    /// Iterate over `root` and its descendants in tree order (preorder),
    /// following `children` edges. `root` is always yielded first, even when
    /// it is out of range.
    pub fn preorder(&self, root: usize) -> impl Iterator<Item = usize> + '_ {
        let mut pending = vec![root];
        std::iter::from_fn(move || {
            let id = pending.pop()?;
            if let Some(node) = self.get_node(id) {
                pending.extend(node.children.iter().rev().copied());
            }
            Some(id)
        })
    }

    /// Iterate over `node` and then its ancestors, nearest first. `node` is
    /// always yielded first, even when it is out of range; the walk then
    /// follows [`Self::ancestors`].
    pub fn inclusive_ancestors(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(node), move |&id| self.parent_of(id))
    }

    /// Whether `ancestor` is `node` or one of its ancestors, following
    /// [`Self::inclusive_ancestors`] (so not through a `<template>` host).
    pub fn is_ancestor_or_self(&self, ancestor: usize, node: usize) -> bool {
        self.inclusive_ancestors(node).any(|id| id == ancestor)
    }

    /// Fragments emitted by the most recent layout pass.
    #[doc(hidden)]
    pub fn layout_fragments(&self) -> &[crate::fragment::LayoutFragment] {
        &self.fragment_tree.fragments
    }

    /// Lines of a text node inside a paragraph laid out by the inline engine,
    /// in the paragraph root's content box.
    ///
    /// `None` for any other node, for a paragraph without lines, and for a
    /// text node that has no glyph on any line and ends none with a
    /// preserved line feed.
    pub fn ifc_text_lines(&self, node: usize) -> Option<crate::layout::IfcTextLines> {
        crate::layout::ifc::text_lines::lines_of(self, node)
    }

    /// Remove `child` from its current parent and return that parent's index.
    /// Return `None` for an unattached node (no-op).
    ///
    /// Primitive for html5ever's `TreeSink::remove_from_parent(target)`.
    pub fn detach_from_parent(&mut self, child: usize) -> Option<usize> {
        let parent = self.parent_of(child)?;
        self.reset_stylesheet_source(parent);
        let kids = &mut self.nodes[parent].children;
        if let Some(pos) = kids.iter().rposition(|&c| c == child) {
            #[cfg(test)]
            tests::DETACH_SHIFT_WORK.set(tests::DETACH_SHIFT_WORK.get() + kids.len() - pos - 1);
            kids.remove(pos);
        }
        if let Some(node) = self.nodes.get_mut(child) {
            node.parent = None;
            self.note_tree_change(child);
        }
        // Removal clears focus even when the node is inserted again right
        // away, as `appendChild` and `insertBefore` moves do (HTML removing
        // steps; only `moveBefore` preserves it).
        self.fix_up_focus();
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        Some(parent)
    }

    /// Detach the given direct children of `parent`, preserving the order
    /// of all remaining children. Duplicate, invalid, or non-child indices
    /// are ignored. Returns the number of detached children.
    ///
    /// Unlike repeated [`Self::detach_from_parent`] calls, this compacts only
    /// this parent's child list, once. Work is proportional to the input and
    /// that child list, plus the removed subtrees' change notifications.
    pub fn detach_children(
        &mut self,
        parent: usize,
        children: impl IntoIterator<Item = usize>,
    ) -> usize {
        let mut removed = 0;
        for child in children {
            #[cfg(test)]
            tests::BULK_CHILD_VISITS.set(tests::BULK_CHILD_VISITS.get() + 1);
            if let Some(node) = self.nodes.get_mut(child)
                && node.parent == Some(parent)
            {
                node.parent = None;
                self.note_tree_change(child);
                removed += 1;
            }
        }
        if removed > 0 {
            self.reset_stylesheet_source(parent);
            let mut kept = std::mem::take(&mut self.nodes[parent].children);
            kept.retain(|&child| {
                #[cfg(test)]
                tests::BULK_CHILD_VISITS.set(tests::BULK_CHILD_VISITS.get() + 1);
                self.parent_of(child) == Some(parent)
            });
            self.nodes[parent].children = kept;
            self.fix_up_focus();
            self.invalidate_layout_cache();
            self.flags_dirty = true;
        }
        removed
    }

    /// Turn the element `id` into an empty HTML element `local_name` with
    /// `attributes`, in place: it keeps its node index and its place in the
    /// tree, its children are detached, and its namespace, prefix, other
    /// attributes and template contents are dropped. A `style` attribute
    /// becomes its inline style. Returns `false`, changing nothing, when
    /// `id` is not an element or an attribute name is invalid.
    ///
    /// Keeping the index lets a copy of a growing document, whose later
    /// copies number the same nodes the same way, stand an element in for
    /// another without moving the nodes after it.
    pub fn rebuild_as_html_element(
        &mut self,
        id: usize,
        local_name: &str,
        attributes: &[(&str, &str)],
    ) -> bool {
        if !self
            .nodes
            .get(id)
            .is_some_and(|node| matches!(node.data, NodeData::Element(_)))
            || !attributes
                .iter()
                .all(|(name, _)| is_valid_attribute_local_name(name))
        {
            return false;
        }
        let children = self.nodes[id].children.clone();
        self.detach_children(id, children);
        self.set_element_attributes(id, Vec::new());
        {
            let element = self.nodes[id]
                .data
                .as_element_mut()
                .expect("checked to be an element above");
            element.tag_name = local_name.into();
            element.namespace = None;
            element.prefix = None;
            element.inline_style = None;
            element.animation_style = None;
            element.template_contents = None;
        }
        for &(name, value) in attributes {
            self.set_element_attribute(id, name, value)
                .expect("checked to be a valid attribute name above");
        }
        self.note_tree_change(id);
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        true
    }

    /// Move all children of `from` to the end of `to`'s children, leaving
    /// `from` empty. Primitive for html5ever's `TreeSink::reparent_children`.
    pub fn reparent_children(&mut self, from: usize, to: usize) {
        self.reset_stylesheet_source(from);
        self.reset_stylesheet_source(to);
        let moved = std::mem::take(&mut self.nodes[from].children);
        self.nodes[to].children.extend(moved.iter().copied());
        for moved_child in moved {
            if let Some(node) = self.nodes.get_mut(moved_child) {
                node.parent = Some(to);
                self.note_tree_change(moved_child);
            }
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
    }

    /// Associate a non-HTML namespace URI with an Element node.
    /// `ns = None` denotes the default HTML namespace; this has no effect on
    /// non-elements. Using `None` for HTML saves memory and enables an O(1)
    /// check in `Element::namespace_uri()`.
    ///
    /// The raikiri-html sink calls this from its qual_names metadata table
    /// during `finish()`. It does not call `invalidate_layout_cache` because
    /// it does not mutate the tree.
    ///
    /// Panics (debug and release): if `id` is not an Element. Calling an
    /// attribute-family setter on a Text or Document node is a caller bug, so
    /// it fails early. Replacing the old `debug_assert_eq!` with
    /// `NodeData::as_element_mut().expect(...)` intentionally makes this panic
    /// in release builds too.
    pub fn set_element_namespace(&mut self, id: usize, ns: Option<SmolStr>) {
        self.set_element_namespace_info(id, ns, None);
    }

    /// The namespace prefix an element was created with, if any.
    pub fn element_prefix(&self, id: usize) -> Option<&str> {
        let NodeData::Element(element) = &self.nodes.get(id)?.data else {
            return None;
        };
        element.prefix.as_deref()
    }

    /// Set an element namespace URI and its source prefix.
    pub fn set_element_namespace_info(
        &mut self,
        id: usize,
        ns: Option<SmolStr>,
        prefix: Option<SmolStr>,
    ) {
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let (namespace_changed, affects_tree_flags, affects_layout) = {
            let e = self.nodes[id]
                .data
                .as_element_mut()
                .expect("set_element_namespace called on non-Element");
            let changed = e.namespace != ns;
            // Only `<svg>` affects the tree flags: the inline-SVG subtree bits
            // depend on the SVG namespace. A `<template>` element's namespace
            // no longer affects membership — ordinary light-DOM children stay
            // in-document regardless, and the inert contents fragment is
            // unreachable from the Document root in any namespace.
            let affects_tree_flags = changed && e.tag_name.as_str() == "svg";
            let affects_layout = changed && e.tag_name.as_str() == "svg";
            e.namespace = ns;
            e.prefix = prefix;
            (changed, affects_tree_flags, affects_layout)
        };
        if namespace_changed {
            if self.nodes[id].tag_name() == Some("base") {
                self.note_base_url_change();
            }
            self.note_named_element_change();
            self.reset_stylesheet_source(id);
        }
        if namespace_changed && affects_tree_flags {
            self.flags_dirty = true;
        }
        if affects_layout {
            self.invalidate_layout_cache();
        }
    }

    /// Associate an attribute list with an Element node.
    /// `attrs` contains `(local, value)` pairs for null-namespace attributes.
    /// A Vec preserves html5ever's source order. The caller must exclude the
    /// `style` attribute, which is wired separately by
    /// [`Document::set_element_inline_style`].
    ///
    /// The raikiri-html sink calls this from its attributes metadata table
    /// during `finish()`. It does not call `invalidate_layout_cache` because
    /// it does not mutate the tree.
    ///
    /// Panics (debug and release): if `id` is not an Element.
    pub fn set_element_attributes(&mut self, id: usize, attrs: Vec<(SmolStr, SmolStr)>) {
        let had_css_type = self.stylesheet_has_css_type(id);
        if self.nodes[id].tag_name() == Some("base") {
            self.note_base_url_change();
        }
        self.note_named_element_change();
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let e = self.nodes[id]
            .data
            .as_element_mut()
            .expect("set_element_attributes called on non-Element");
        e.attributes = attrs
            .into_iter()
            .map(|(local, value)| Attr {
                namespace: None,
                prefix: None,
                local,
                value,
            })
            .collect();
        self.reset_stylesheet_if_type_changed(id, had_css_type);
    }

    /// Set one namespace-qualified attribute on an element.
    pub fn set_element_namespaced_attribute(
        &mut self,
        id: usize,
        namespace: impl Into<SmolStr>,
        prefix: Option<SmolStr>,
        local: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), String> {
        let namespace = namespace.into();
        let local = local.into();
        if namespace.is_empty() || !is_valid_attribute_local_name(local.as_str()) {
            return Err("invalid namespace-qualified attribute name".to_owned());
        }
        let value = value.into();
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let element = self.nodes[id]
            .data
            .as_element_mut()
            .expect("set_element_namespaced_attribute called on non-Element");
        if let Some(existing) = element.attributes.iter_mut().find(|attribute| {
            attribute.namespace.as_deref() == Some(namespace.as_str()) && attribute.local == local
        }) {
            existing.prefix = prefix;
            existing.value = value;
        } else {
            element.attributes.push(Attr {
                namespace: Some(namespace),
                prefix,
                local,
                value,
            });
        }
        Ok(())
    }

    /// Set one null-namespace attribute on an element.
    ///
    /// The first existing entry keeps its source-order position; duplicate
    /// entries with the same local name are removed. A missing attribute is
    /// appended. The `style` attribute is stored in the separate
    /// inline-style slot used by [`Document::set_element_inline_style`], never
    /// in `ElementData::attributes`.
    ///
    /// This updates attribute metadata only; like [`Document::set_element_attributes`],
    /// it does not invalidate layout caches or mark tree membership dirty.
    /// Stored page placements and links are cleared.
    ///
    /// Returns an error when `local` is not a valid DOM attribute local name.
    /// HTML-namespace element names are ASCII-lowercased; foreign-content
    /// names preserve their case.
    ///
    /// Panics (debug + release): `id` is not an Element.
    pub fn set_element_attribute(
        &mut self,
        id: usize,
        local: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), String> {
        self.set_null_namespace_attribute(id, local.into(), value.into(), true)
    }

    /// Set one null-namespace attribute by its exact local name, as DOM
    /// `setAttributeNS(null, ...)` does: unlike
    /// [`Document::set_element_attribute`], an HTML element's name is not
    /// ASCII-lowercased, so `RESULT` and `result` are distinct attributes.
    ///
    /// Panics (debug + release): `id` is not an Element.
    pub fn set_element_attribute_exact(
        &mut self,
        id: usize,
        local: impl Into<SmolStr>,
        value: impl Into<SmolStr>,
    ) -> Result<(), String> {
        self.set_null_namespace_attribute(id, local.into(), value.into(), false)
    }

    fn set_null_namespace_attribute(
        &mut self,
        id: usize,
        local: SmolStr,
        value: SmolStr,
        fold_html_case: bool,
    ) -> Result<(), String> {
        if !is_valid_attribute_local_name(local.as_str()) {
            return Err(format!("invalid attribute name: {local}"));
        }
        let had_css_type = local
            .eq_ignore_ascii_case("type")
            .then(|| self.stylesheet_has_css_type(id));
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let NodeData::Element(element) = &self.nodes[id].data else {
            panic!("set_element_attribute called on non-Element");
        };
        let html_element = element
            .namespace
            .as_deref()
            .is_none_or(|namespace| namespace == XHTML_NAMESPACE_URI);
        let local: SmolStr = if html_element && fold_html_case {
            local.to_ascii_lowercase().into()
        } else {
            local
        };
        if local.as_str() == "href" && self.nodes[id].tag_name() == Some("base") {
            self.note_base_url_change();
        }
        if local.as_str() == "style" {
            // Keep the storage invariant even if a caller previously populated
            // the full-list setter with a style entry by mistake.
            let element = self.nodes[id]
                .data
                .as_element_mut()
                .expect("set_element_attribute called on non-Element");
            element
                .attributes
                .retain(|attr| attr.namespace.is_some() || attr.local != local);
            self.set_element_inline_style(id, Some(value));
            return Ok(());
        }

        if matches!(local.as_str(), "id" | "name") {
            self.note_named_element_change();
        }
        // Whether this write resizes a canvas bitmap. Computed before the
        // exclusive borrow below so the immutable canvas check does not
        // conflict with it.
        let is_canvas_size_attr =
            matches!(local.as_str(), "width" | "height") && self.is_canvas_element(id);
        {
            let element = self.nodes[id]
                .data
                .as_element_mut()
                .expect("set_element_attribute called on non-Element");
            let mut found = false;
            element.attributes.retain_mut(|attr| {
                if attr.namespace.is_none() && attr.local == local {
                    if found {
                        false
                    } else {
                        found = true;
                        attr.value = value.clone();
                        true
                    }
                } else {
                    true
                }
            });
            if !found {
                element.attributes.push(Attr {
                    namespace: None,
                    prefix: None,
                    local: local.clone(),
                    value: value.clone(),
                });
            }
        }
        // A canvas width/height change resizes and clears the bitmap (HTML
        // Standard §4.12.5 always clears, even when the size is unchanged)
        // and changes the intrinsic size, so layout caches must be
        // invalidated the same way image resolution does. Oversized or
        // over-budget bitmaps remain implicitly transparent without storage.
        if let Some(had_css_type) = had_css_type {
            self.reset_stylesheet_if_type_changed(id, had_css_type);
        }
        if is_canvas_size_attr {
            self.reset_canvas_bitmap_for_current_size(id);
            self.invalidate_layout_cache();
        }
        Ok(())
    }

    /// Remove the attribute with namespace `namespace` (`None` for the null
    /// namespace) and exactly the local name `local`, as DOM
    /// `removeAttributeNS` does: no ASCII case folding on any element.
    /// Returns the removed value. The inline `style` slot and canvas sizing
    /// are left alone; callers route a lowercase null-namespace name through
    /// [`Document::remove_element_attribute`] instead.
    ///
    /// Panics (debug + release): `id` is not an Element.
    pub fn remove_element_attribute_ns(
        &mut self,
        id: usize,
        namespace: Option<&str>,
        local: &str,
    ) -> Option<SmolStr> {
        let element = self.nodes[id]
            .data
            .as_element_mut()
            .expect("remove_element_attribute_ns called on non-Element");
        let position = element.attributes.iter().position(|attribute| {
            attribute.namespace.as_deref() == namespace && attribute.local == local
        })?;
        if namespace.is_none() && local == "href" && self.nodes[id].tag_name() == Some("base") {
            self.note_base_url_change();
        }
        if namespace.is_none() && matches!(local, "id" | "name") {
            self.note_named_element_change();
        }
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let element = self.nodes[id]
            .data
            .as_element_mut()
            .expect("remove_element_attribute_ns called on non-Element");
        let value = element.attributes.remove(position).value;
        if namespace.is_none()
            && local == "type"
            && !value.is_empty()
            && !value.eq_ignore_ascii_case("text/css")
        {
            self.reset_stylesheet_source(id);
        }
        Some(value)
    }

    /// Remove one null-namespace attribute from an element and return its
    /// stored value, if present. All matching entries are removed. The
    /// separate inline-style slot is used for `style` and is cleared by this
    /// method as well.
    ///
    /// This updates attribute metadata only; it does not invalidate layout
    /// caches or mark tree membership dirty.
    /// Stored page placements and links are cleared.
    ///
    /// Returns an error when `local` is not a valid DOM attribute local name.
    /// HTML-namespace element names are ASCII-lowercased; foreign-content
    /// names preserve their case.
    ///
    /// Panics (debug + release): `id` is not an Element.
    pub fn remove_element_attribute(
        &mut self,
        id: usize,
        local: &str,
    ) -> Result<Option<SmolStr>, String> {
        if !is_valid_attribute_local_name(local) {
            return Err(format!("invalid attribute name: {local}"));
        }
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let NodeData::Element(element) = &self.nodes[id].data else {
            panic!("remove_element_attribute called on non-Element");
        };
        let html_element = element
            .namespace
            .as_deref()
            .is_none_or(|namespace| namespace == XHTML_NAMESPACE_URI);
        let local = if html_element {
            local.to_ascii_lowercase()
        } else {
            local.to_owned()
        };
        let is_canvas_size_attr =
            matches!(local.as_str(), "width" | "height") && self.is_canvas_element(id);
        let had_css_type = (local == "type").then(|| self.stylesheet_has_css_type(id));
        let first_value = {
            let element = self.nodes[id]
                .data
                .as_element_mut()
                .expect("remove_element_attribute called on non-Element");
            if local == "style" {
                // Remove any legacy/misrouted list entries as well as the actual
                // inline-style value, so `attr("style")` has one source of truth.
                let legacy_value = element
                    .attributes
                    .iter()
                    .find(|attr| attr.namespace.is_none() && attr.local.as_str() == local)
                    .map(|attr| attr.value.clone());
                element
                    .attributes
                    .retain(|attr| attr.namespace.is_some() || attr.local.as_str() != local);
                return Ok(element.inline_style.take().or(legacy_value));
            }

            let first_value = element
                .attributes
                .iter()
                .find(|attr| attr.namespace.is_none() && attr.local.as_str() == local)
                .map(|attr| attr.value.clone());
            element
                .attributes
                .retain(|attr| attr.namespace.is_some() || attr.local.as_str() != local);
            first_value
        };
        if first_value.is_some()
            && local.as_str() == "href"
            && self.nodes[id].tag_name() == Some("base")
        {
            self.note_base_url_change();
        }
        if first_value.is_some() && matches!(local.as_str(), "id" | "name") {
            self.note_named_element_change();
        }
        // Removing a canvas width/height attribute reverts to the default
        // size (HTML Standard §4.12.5), clearing the bitmap and changing the
        // intrinsic size. Only when the attribute actually existed: removing
        // a missing attribute is a no-op.
        if let Some(had_css_type) = had_css_type {
            self.reset_stylesheet_if_type_changed(id, had_css_type);
        }
        if is_canvas_size_attr && first_value.is_some() {
            self.reset_canvas_bitmap_for_current_size(id);
            self.invalidate_layout_cache();
        }
        Ok(first_value)
    }

    /// Return an element's concatenated descendant text, excluding comments and processing instructions.
    pub fn element_text_content(&self, id: usize) -> Option<String> {
        let element = self.nodes.get(id)?;
        if !matches!(&element.data, NodeData::Element(_)) {
            return None;
        }
        let mut text = String::new();
        let mut pending: Vec<usize> = element.children.iter().rev().copied().collect();
        while let Some(child) = pending.pop() {
            let node = self.nodes.get(child)?;
            if let Some(content) = node.text_content() {
                text.push_str(content);
            } else {
                pending.extend(node.children.iter().rev().copied());
            }
        }
        Some(text)
    }

    /// Replace an element's children with a single text node, or no children for empty text.
    ///
    /// Removed nodes remain allocated in the arena but are detached, preserving stable handles.
    pub fn set_element_text_content(
        &mut self,
        id: usize,
        text: impl Into<SmolStr>,
    ) -> Result<(), String> {
        let Some(node) = self.nodes.get(id) else {
            return Err(format!("textContent target index {id} is out of range"));
        };
        if !matches!(&node.data, NodeData::Element(_)) {
            return Err(format!("textContent target index {id} is not an Element"));
        }
        let text = text.into();
        self.reset_stylesheet_source(id);
        let removed: Vec<usize> = std::mem::take(&mut self.nodes[id].children);
        for old_child in removed {
            if let Some(node) = self.nodes.get_mut(old_child)
                && node.parent == Some(id)
            {
                node.parent = None;
                self.note_tree_change(old_child);
            }
        }
        if !text.is_empty() {
            let text_id = self.nodes.len();
            self.nodes.push(Node::new_text(text));
            self.nodes[id].children.push(text_id);
            if let Some(node) = self.nodes.get_mut(text_id) {
                node.parent = Some(id);
                self.note_tree_change(text_id);
            }
        }
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        Ok(())
    }

    /// Replace `target_parent`'s children with deep copies of
    /// `source_parent`'s children from another document.
    ///
    /// Existing target child nodes stay allocated in the arena, but are
    /// detached from their parent. New elements preserve their tag name,
    /// namespace, null-namespace attributes, inline style, and source order;
    /// text, comments, and processing instructions are copied as nodes.
    /// Template contents are copied into a fresh detached fragment root.
    /// Attribute `style` remains in the separate inline-style slot.
    ///
    /// Existing children are detached together by clearing their parent's
    /// child list. Tree changes mark layout caches and flat-tree membership
    /// dirty in the usual way. The source document is not modified.
    ///
    /// Copied styles pass through the same foreign calc sanitization as
    /// `append_element`, so the target never takes ownership of the source
    /// arena's calc handles. The layout bridge rebuilds owned calc handles
    /// from computed values before the next layout pass.
    pub fn replace_children_from(
        &mut self,
        target_parent: usize,
        source_document: &Document,
        source_parent: usize,
    ) {
        let target_parent = self.nodes[target_parent]
            .template_contents()
            .unwrap_or(target_parent);
        self.reset_stylesheet_source(target_parent);
        if !self.nodes[target_parent].children.is_empty() {
            // The parent is already known. Avoid a whole-arena parent lookup
            // and shifting the remaining child IDs for every removed child.
            let removed: Vec<usize> = std::mem::take(&mut self.nodes[target_parent].children);
            for old_child in removed {
                if let Some(node) = self.nodes.get_mut(old_child)
                    && node.parent == Some(target_parent)
                {
                    node.parent = None;
                    self.note_tree_change(old_child);
                }
            }
            self.invalidate_layout_cache();
            self.flags_dirty = true;
        }

        // A LIFO worklist avoids recursion on deeply nested parsed documents.
        // Push siblings in reverse so each subtree is copied in source order.
        let mut pending: Vec<(usize, usize)> = source_document.nodes[source_parent]
            .children
            .iter()
            .rev()
            .map(|&child| (child, target_parent))
            .collect();

        while let Some((source_id, target_parent)) = pending.pop() {
            let source_node = &source_document.nodes[source_id];
            let source_children = source_node.children.clone();

            match &source_node.data {
                NodeData::Element(element) => {
                    let new_id = self.append_element(
                        Some(target_parent),
                        element.tag_name.clone(),
                        element.inline_style.clone(),
                    );
                    self.set_element_namespace_info(
                        new_id,
                        element.namespace.clone(),
                        element.prefix.clone(),
                    );
                    self.set_element_attributes(
                        new_id,
                        element
                            .attributes
                            .iter()
                            .filter(|attr| {
                                attr.namespace.is_none() && attr.local.as_str() != "style"
                            })
                            .map(|attr| (attr.local.clone(), attr.value.clone()))
                            .collect(),
                    );
                    for attr in element
                        .attributes
                        .iter()
                        .filter(|attr| attr.namespace.is_some())
                    {
                        self.set_element_namespaced_attribute(
                            new_id,
                            attr.namespace.clone().unwrap_or_default(),
                            attr.prefix.clone(),
                            attr.local.clone(),
                            attr.value.clone(),
                        )
                        .expect("source namespace-qualified attribute was valid");
                    }

                    if let Some(source_fragment) = element.template_contents {
                        let target_fragment = self.allocate_template_fragment_root(new_id);
                        pending.extend(
                            source_document.nodes[source_fragment]
                                .children
                                .iter()
                                .rev()
                                .map(|&child| (child, target_fragment)),
                        );
                    }
                    pending.extend(source_children.iter().rev().map(|&child| (child, new_id)));
                }
                NodeData::Text(text) => {
                    let new_id = self.append_text_content(target_parent, text.text_content.clone());
                    pending.extend(source_children.iter().rev().map(|&child| (child, new_id)));
                }
                NodeData::Comment(text) => {
                    let new_id = self.append_comment(Some(target_parent), text.clone());
                    pending.extend(source_children.iter().rev().map(|&child| (child, new_id)));
                }
                NodeData::ProcessingInstruction { target, data } => {
                    let new_id = self.append_processing_instruction(
                        Some(target_parent),
                        target.clone(),
                        data.clone(),
                    );
                    pending.extend(source_children.iter().rev().map(|&child| (child, new_id)));
                }
                // A DocumentFragment is a container, not a child node. Match
                // DOM insertion semantics by splicing its children in place.
                NodeData::DocumentFragment => {
                    pending.extend(
                        source_children
                            .iter()
                            .rev()
                            .map(|&child| (child, target_parent)),
                    );
                }
                NodeData::Document => {
                    panic!("replace_children_from cannot copy a Document node as a child");
                }
            }
        }
    }

    /// Serialize a node's children as an HTML fragment using the current arena
    /// state. This is suitable for reading live `innerHTML`; it does not use or
    /// retain an original source string.
    ///
    /// Follows the HTML fragment serializing algorithm (HTML Standard section
    /// 13.3, serialising HTML fragments): attribute names are emitted as stored
    /// without validation, attribute values and text use the escaping-a-string
    /// algorithm, comments and processing instructions are preserved, and HTML
    /// void elements are emitted without end tags. Template elements serialize
    /// their contents fragment rather than ordinary children.
    ///
    /// Escaping replaces `&` with `&amp;` and no-break space (U+00A0) with
    /// `&nbsp;` in both modes; attribute mode additionally replaces `"` with
    /// `&quot;`, while text mode replaces `<` with `&lt;` and `>` with `&gt;`.
    /// In particular `<`, `>` and `'` stay as-is inside attribute values and
    /// `'` stays as-is in text.
    ///
    /// Returns an error for an out-of-range parent, a non-container parent, or
    /// malformed child/template-fragment indices in the arena.
    pub fn serialize_inner_html(&self, parent: usize) -> Result<String, String> {
        fn push_escaped(output: &mut String, value: &str, attribute: bool) {
            // HTML escaping-a-string (section 13.3): `&` and U+00A0 in both
            // modes, `"` only in attribute mode, `<` and `>` only in text mode.
            for ch in value.chars() {
                match ch {
                    '&' => output.push_str("&amp;"),
                    '\u{a0}' => output.push_str("&nbsp;"),
                    '"' if attribute => output.push_str("&quot;"),
                    '<' if !attribute => output.push_str("&lt;"),
                    '>' if !attribute => output.push_str("&gt;"),
                    _ => output.push(ch),
                }
            }
        }

        enum Task<'a> {
            Node(usize, bool),
            EndTag(Option<&'a str>, &'a str),
        }

        let parent_node = self
            .nodes
            .get(parent)
            .ok_or_else(|| format!("innerHTML parent index {parent} is out of range"))?;
        if !matches!(
            &parent_node.data,
            NodeData::Document | NodeData::DocumentFragment | NodeData::Element(_)
        ) {
            return Err(format!(
                "innerHTML parent index {parent} is not a container node"
            ));
        }

        let initial_children = if let NodeData::Element(element) = &parent_node.data {
            if let Some(fragment_id) = element.template_contents {
                let fragment = self.nodes.get(fragment_id).ok_or_else(|| {
                    format!("template contents fragment index {fragment_id} is out of range")
                })?;
                if !matches!(&fragment.data, NodeData::DocumentFragment) {
                    return Err(format!(
                        "template contents index {fragment_id} is not a fragment"
                    ));
                }
                &fragment.children
            } else {
                &parent_node.children
            }
        } else {
            &parent_node.children
        };
        let parent_raw_text = match &parent_node.data {
            NodeData::Element(element) => {
                is_html_raw_text_element(element.namespace.as_deref(), element.tag_name.as_str())
            }
            _ => false,
        };
        let mut output = String::new();
        let mut pending: Vec<Task> = initial_children
            .iter()
            .rev()
            .map(|&child| Task::Node(child, parent_raw_text))
            .collect();

        while let Some(task) = pending.pop() {
            match task {
                Task::EndTag(prefix, tag) => {
                    output.push_str("</");
                    push_html_element_name(&mut output, prefix, tag);
                    output.push('>');
                }
                Task::Node(id, raw_text_parent) => {
                    let node = self
                        .nodes
                        .get(id)
                        .ok_or_else(|| format!("innerHTML child index {id} is out of range"))?;
                    match &node.data {
                        NodeData::Element(element) => {
                            let tag = element.tag_name.as_str();
                            let prefix = serialized_element_prefix(element);
                            output.push('<');
                            push_html_element_name(&mut output, prefix, tag);
                            for attr in &element.attributes {
                                // `style` is represented by inline_style and
                                // must have only one serialized source.
                                // Attribute names are emitted as stored: HTML
                                // fragment serialization never validates them.
                                if attr.local.as_str() == "style" {
                                    continue;
                                }
                                output.push(' ');
                                output.push_str(attr.local.as_str());
                                output.push_str("=\"");
                                push_escaped(&mut output, attr.value.as_str(), true);
                                output.push('"');
                            }
                            if let Some(style) = &element.inline_style {
                                output.push_str(" style=\"");
                                push_escaped(&mut output, style.as_str(), true);
                                output.push('"');
                            }
                            output.push('>');

                            let is_html_void = element.namespace.is_none()
                                && [
                                    "area", "base", "br", "col", "embed", "hr", "img", "input",
                                    "link", "meta", "param", "source", "track", "wbr",
                                ]
                                .iter()
                                .any(|void_tag| tag.eq_ignore_ascii_case(void_tag));
                            if is_html_void {
                                continue;
                            }

                            let children = if let Some(fragment_id) = element.template_contents {
                                let fragment = self.nodes.get(fragment_id).ok_or_else(|| {
                                    format!(
                                        "template contents fragment index {fragment_id} is out of range"
                                    )
                                })?;
                                if !matches!(&fragment.data, NodeData::DocumentFragment) {
                                    return Err(format!(
                                        "template contents index {fragment_id} is not a fragment"
                                    ));
                                }
                                &fragment.children
                            } else {
                                &node.children
                            };
                            pending.push(Task::EndTag(prefix, tag));
                            let raw_text = is_html_raw_text_element(
                                element.namespace.as_deref(),
                                element.tag_name.as_str(),
                            );
                            pending.extend(
                                children
                                    .iter()
                                    .rev()
                                    .map(|&child| Task::Node(child, raw_text)),
                            );
                        }
                        NodeData::Text(text) => {
                            if raw_text_parent {
                                output.push_str(text.text_content.as_str());
                            } else {
                                push_escaped(&mut output, text.text_content.as_str(), false);
                            }
                        }
                        NodeData::Comment(text) => {
                            output.push_str("<!--");
                            output.push_str(text.as_str());
                            output.push_str("-->");
                        }
                        NodeData::ProcessingInstruction { target, data } => {
                            output.push_str("<?");
                            output.push_str(target.as_str());
                            if !data.is_empty() {
                                output.push(' ');
                                output.push_str(data.as_str());
                            }
                            output.push_str("?>");
                        }
                        NodeData::DocumentFragment => {
                            pending.extend(
                                node.children
                                    .iter()
                                    .rev()
                                    .map(|&child| Task::Node(child, raw_text_parent)),
                            );
                        }
                        NodeData::Document => {
                            return Err(format!(
                                "innerHTML cannot serialize Document node {id} as a child"
                            ));
                        }
                    }
                }
            }
        }

        Ok(output)
    }

    /// Allocate a new contents fragment root for a `<template>` element and
    /// store its arena index in the element's `template_contents` slot.
    ///
    /// # Fragment root shape (NodeData::DocumentFragment)
    ///
    /// The fragment root is allocated detached in the `Document.nodes` arena
    /// (without a parent and unreachable from the Document root). Previously
    /// represented as an Element with a `"#document-fragment"` pseudo-tag, it
    /// now has the dedicated `NodeData::DocumentFragment` variant:
    /// - It has `NodeKind::DocumentFragment`, not Element, so the Element gate
    ///   automatically skips it during CSS selection and cascade.
    /// - `tag_name()` returns `None`, eliminating pseudo-tag pollution.
    /// - `is_in_document()` is false: after `flags_dirty=true`, step 1 of
    ///   `mark_in_document_flags` clears the bit, and step 2 cannot reach it.
    ///
    /// # html5ever integration
    ///
    /// When `ElementFlags::template` passed to html5ever's
    /// `TreeSink::create_element` is true, the sink calls this method to create
    /// a fragment root and store it in the template element's `template_contents`
    /// slot. Thereafter, `TreeSink::get_template_contents` returns the fragment
    /// root index, and html5ever appends template contents as its children
    /// (the template element's own children remain empty).
    ///
    /// Equivalent to `create_template_contents` in blitz's
    /// `blitz-dom::html_sink::HtmlSink::create_element`.
    ///
    /// # Panics
    ///
    /// - `template_id` is not an Element (release and debug). Wiring a fragment
    ///   root to a non-template node is a caller bug, so it fails early.
    /// - The Element at `template_id` has a `tag_name` other than `"template"`
    ///   (release and debug). In html5ever,
    ///   [`ElementFlags::template`](https://docs.rs/markup5ever/latest/markup5ever/interface/tree_builder/struct.ElementFlags.html#structfield.template)
    ///   is true only for an HTML namespace `<template>` element. This entry
    ///   point therefore accepts only template elements; passing an ordinary
    ///   element is a caller bug.
    /// - The `template_contents` slot of `template_id` is already populated
    ///   (debug only). The sink must call this method once per template element;
    ///   a second call silently orphans the old fragment root, so debug builds
    ///   fail. Release builds allow overwriting for a future mutation runtime.
    ///
    /// Returns: the arena index of the newly allocated fragment root.
    pub fn allocate_template_fragment_root(&mut self, template_id: usize) -> usize {
        // Precondition: template_id is an Element with tag_name == "template"
        // and an unpopulated template_contents slot. Validate immutably first
        // to avoid a borrow conflict with the later &mut self operation.
        {
            let data = match &self.nodes[template_id].data {
                NodeData::Element(e) => e.as_ref(),
                _ => panic!("allocate_template_fragment_root called on non-Element"),
            };
            assert_eq!(
                data.tag_name.as_str(),
                "template",
                "allocate_template_fragment_root called on non-<template> element (tag = {:?})",
                data.tag_name.as_str(),
            );
            debug_assert!(
                data.template_contents.is_none(),
                "allocate_template_fragment_root called twice on the same template \
                 (would orphan the previous fragment root at arena index {:?})",
                data.template_contents,
            );
        }
        // Step 1: Allocate the fragment root as a detached DocumentFragment,
        // replacing the old append_element(None, "#document-fragment", ...)
        // pseudo-tag. Setting flags_dirty explicitly lets the later
        // mark_in_document_flags clear the default IS_IN_DOCUMENT bit in step 1.
        let frag_root = self.nodes.len();
        self.nodes.push(Node::new_document_fragment());
        self.invalidate_layout_cache();
        self.flags_dirty = true;
        // Step 2: Store the fragment root index in the template element's
        // template_contents slot. The precondition check already validated the
        // element and tag_name, so no second validation is needed.
        let e = self.nodes[template_id]
            .data
            .as_element_mut()
            .expect("allocate_template_fragment_root: element vanished between checks");
        e.template_contents = Some(frag_root);
        self.note_tree_change(template_id);
        frag_root
    }

    /// Update an Element node's `inline_style` after creation.
    /// During `finish()`, the sink extracts `style="..."` from its metadata
    /// table and calls this method. The raw string is sufficient; the Element
    /// trait implementation ([`raikiri_traits::Element::inline_style_source`])
    /// normalizes an empty `style=""` to `None`. The storage layer does not
    /// repeat that normalization.
    ///
    /// Panics (debug and release): if `id` is not an Element.
    pub fn set_element_inline_style(&mut self, id: usize, inline_style: Option<SmolStr>) {
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let e = self.nodes[id]
            .data
            .as_element_mut()
            .expect("set_element_inline_style called on non-Element");
        e.inline_style = inline_style;
    }

    /// Clone the element's immutable inline-style source, preserving an absent
    /// attribute separately from an explicitly empty one. Heap strings share
    /// storage with the document, so readers can retain and compare snapshots
    /// without copying the full source on every read. Returns `None` for a
    /// missing node, a non-element, or an absent `style` attribute.
    pub fn element_inline_style_snapshot(&self, id: usize) -> Option<SmolStr> {
        let NodeData::Element(element) = &self.nodes.get(id)?.data else {
            return None;
        };
        element.inline_style.clone()
    }

    /// Update an Element's sampled animation declarations without changing
    /// its authored `style` attribute.
    ///
    /// Passing `None` clears the animation-style source. The runtime that
    /// samples animations is responsible for marking style/layout dirty.
    ///
    /// Panics (debug and release): if `id` is not an Element.
    pub fn set_element_animation_style(&mut self, id: usize, animation_style: Option<SmolStr>) {
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        let element = self.nodes[id]
            .data
            .as_element_mut()
            .expect("set_element_animation_style called on non-Element");
        element.animation_style = animation_style;
    }

    /// A new document holding only `nodes` of this one, in that order: node
    /// `i` of the new document is `nodes[i]` of this one.
    ///
    /// `nodes` lists the Document root first and the other nodes in
    /// document order, for example the ancestors of an element from the root
    /// down followed by the element's subtree in preorder. A copied node's
    /// children are its children that are listed; a node whose parent is not
    /// listed before it is left detached. The copies keep their data (attributes, text, resolved
    /// image sizes, canvas bitmaps) and the document keeps its fonts and
    /// decoded marker images, but no layout state is carried over: the new
    /// document is laid out from scratch with a cascade renumbered the same
    /// way (`CascadeResult::extract` in raikiri-style). `<template>`
    /// contents, which are outside the tree, are not copied.
    ///
    /// The cost is proportional to the number of nodes listed, not to the
    /// size of this document. Panics if a listed index is out of range.
    pub fn extract_nodes(&self, nodes: &[usize]) -> Document {
        // Every field is named so that a new one has to be considered here.
        let Document {
            tree_changes: _,
            named_elements: _,
            base_url_inputs: _,
            stylesheet_revision: _,
            stylesheet_sources,
            window_source_ids: _,
            window_columns: _,
            table_objects: _,
            page_projection: _,
            inline_svg_cache: _,
            nodes: arena,
            resolved_image_urls,
            selected_image_urls,
            focused,
            focus_hidden,
            canvas_bitmap_bytes: _,
            list_marker_images,
            outside_marker_leading: _,
            content_images,
            shape_images,
            margin_box_images,
            counter_snapshot_cache: _,
            compact_counter_snapshot_cache: _,
            root: _,
            layout_dirty: _,
            forced_break_clearance: _,
            forced_break_line_clearance: _,
            forced_break_float_floor: _,
            forced_break_line_float_floor: _,
            named_break_floats: _,
            page_name_breaks: _,
            clearance_breaks: _,
            ifc,
            normal_line_height,
            layout_cascade_generation: _,
            layout_paged: _,
            fixed_page_area: _,
            fixed_static_page_origins: _,
            sticky_offsets: _,
            quirks_percentage_height_bases: _,
            quirks_body_fill: _,
            skips_quirks_fill: _,
            oof_coordinates: _,
            continuation_break: _,
            continuation_margin: _,
            skipped_displays: _,
            earlier_fragments: _,
            later_fragments: _,
            flags_dirty: _,
            stylesheets,
            pagination_block_styles: _,
            normal_block_shifts: _,
            box_style_data: _,
            layout_cache_context: _,
            fragment_tree: _,
            may_have_column_results: _,
            column_rules: _,
            quirks_mode,
            fragmentation_media,
            target_values,
            base_url,
        } = self;

        let new_of_old: std::collections::HashMap<usize, usize> = nodes
            .iter()
            .enumerate()
            .map(|(new, &old)| (old, new))
            .collect();
        let mut copied: Vec<Node> = nodes
            .iter()
            .map(|&old| {
                // Source nodes only: an anonymous cell key is out of range.
                let source = &arena.as_slice()[old];
                let mut node = Node::new_document();
                node.data = source.data.clone();
                if let Some(element) = node.data.as_element_mut()
                    && element.template_contents.is_some()
                {
                    element.template_contents = None;
                }
                node.flags = source.flags;
                node
            })
            .collect();
        for (new, &old) in nodes.iter().enumerate().skip(1) {
            let parent = arena[old]
                .parent
                .and_then(|parent| new_of_old.get(&parent).copied())
                .filter(|&parent| parent < new);
            if let Some(parent) = parent {
                copied[new].parent = Some(parent);
                copied[parent].children.push(new);
            }
        }

        let mut document = Document::new();
        document.nodes = copied.into();
        document.root = 0;
        document.stylesheet_sources = remap_keys(stylesheet_sources, nodes);
        document.resolved_image_urls = remap_keys(resolved_image_urls, nodes);
        document.selected_image_urls = remap_keys(selected_image_urls, nodes);
        document.focused = focused.and_then(|old| new_of_old.get(&old).copied());
        document.focus_hidden = *focus_hidden;
        // A focused element copied without its ancestors is detached.
        document.fix_up_focus();
        document.list_marker_images = remap_keys(list_marker_images, nodes);
        document.content_images = remap_keys(content_images, nodes);
        document.shape_images = remap_keys(shape_images, nodes);
        document.margin_box_images = margin_box_images.clone();
        document.canvas_bitmap_bytes = CanvasBitmapByteCount(None);
        document.ifc = ifc.clone();
        document.normal_line_height = normal_line_height.clone();
        document.stylesheets = stylesheets.clone();
        document.quirks_mode = *quirks_mode;
        document.fragmentation_media = *fragmentation_media;
        document.target_values = target_values.clone();
        document.base_url = base_url.clone();
        document.layout_dirty = true;
        document.flags_dirty = true;
        document
    }

    /// Apply a predicate to every node's children Vec and remove entries for
    /// which it returns `false`. This generic bulk-detach primitive avoids N
    /// calls to `detach_from_parent` at O(K*N), preventing quadratic work on
    /// large, attacker-controlled mutations. It also calls
    /// `invalidate_layout_cache` because it mutates the tree.
    ///
    /// **Historical note**: The old raikiri-html sink used
    /// `strip_non_element_stubs` to remove Comment / PI stubs represented as
    /// unimplemented Elements in bulk. That use disappeared when Comment and
    /// ProcessingInstruction became permanent `NodeData` variants in the
    /// tree and `mark_in_document_flags` began clearing IS_IN_DOCUMENT for them.
    /// This helper remains for a future mutation runtime and consumers that
    /// build trees directly. It sets [`flags_dirty`](Self#structfield.flags_dirty)
    /// to `true` on topology changes, like the other mutation primitives.
    pub fn retain_children(&mut self, mut predicate: impl FnMut(usize) -> bool) {
        let mut any_removed = false;
        for parent_id in 0..self.nodes.len() {
            let children = std::mem::take(&mut self.nodes[parent_id].children);
            let mut kept = Vec::with_capacity(children.len());
            for child in children {
                if predicate(child) {
                    kept.push(child);
                } else {
                    any_removed = true;
                    self.reset_stylesheet_source(parent_id);
                    if let Some(node) = self.nodes.get_mut(child)
                        && node.parent == Some(parent_id)
                    {
                        node.parent = None;
                        self.note_tree_change(child);
                    }
                }
            }
            self.nodes[parent_id].children = kept;
        }
        if any_removed {
            self.invalidate_layout_cache();
            self.flags_dirty = true;
        }
    }

    /// Recompute the flat tree membership bit (`IS_IN_DOCUMENT`) for all arena
    /// nodes when the dirty flag is set, including Comment and PI nodes.
    /// Called by sink.finish() and after mutation batches.
    ///
    /// **Nodes whose bits are cleared** (postcondition):
    /// - Nodes unreachable from the Document root (detached / unreachable).
    ///   This includes a `<template>` element's contents: the parser stores
    ///   them under a detached `NodeData::DocumentFragment` root (see
    ///   [`Document::allocate_template_fragment_root`]), never as children of
    ///   the `<template>` element itself, so the DFS below cannot reach them.
    /// - `NodeData::Comment` / `NodeData::ProcessingInstruction` variant
    ///   (**cleared even when reachable**: unrendered kinds are consistently
    ///   skipped during flat tree rendering traversal).
    ///
    /// Ordinary light-DOM children appended directly under a `<template>`
    /// element (for example via DOM `appendChild`) stay set: per HTML §4.12.3
    /// the template contents fragment is a separate node rather than the
    /// element's children, so those children are in the document tree like
    /// any other reachable node. Only the associated contents fragment is
    /// inert.
    ///
    /// `NodeData::DocumentFragment` is usually detached, so the DFS in step 2
    /// cannot reach it and its bit remains cleared from step 1. No kind-based
    /// clearing is needed.
    ///
    /// Algorithm:
    /// 1. Clear every arena node's bit first, so detached or unreachable nodes
    ///    do not retain the default value of true.
    /// 2. Set bits with an iterative DFS from the Document root.
    ///    Do not set Comment / PI bits even when reachable (kind gate).
    ///
    /// Detailed implementation contracts:
    /// - During foster parenting, `Document::retain_children` or
    ///   `detach_from_parent` can remove only an arena child pointer, leaving a
    ///   node transiently detached. Step 1 clears every node, so such a node
    ///   cannot retain in_document=true.
    /// - An iterative Vec stack avoids stack overflow on deep DOM trees.
    /// - This method changes Taffy's effective child tree, which `TaffyChildIter`
    ///   filters with `is_in_document()`. It also invalidates the layout cache
    ///   afterward; otherwise the next `compute_child_layout` could reuse a
    ///   cached result with stale child ordering.
    /// - When `flags_dirty` is false, this method is an idempotent O(1) no-op.
    ///   Mutation primitives set the dirty flag, so observation code can call
    ///   this method each time with amortized overhead. Consumers must follow
    ///   the "mutation batch → mark → observation" contract to avoid regressions
    ///   if a primitive ever fails to update the flag.
    pub fn mark_in_document_flags(&mut self) {
        const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
        // Return early when clean. Immediately after parse.finish() the flag
        // is dirty and triggers recomputation; repeated calls without a later
        // mutation do not recompute.
        if !self.flags_dirty {
            return;
        }
        self.flags_dirty = false;
        // Counter snapshots skip nodes outside the document, so ones taken
        // before the bits below were refreshed are stale.
        self.counter_snapshot_cache.take();
        self.compact_counter_snapshot_cache.take();
        // Step 1: Clear every arena node's bit. Node::new_* constructors set
        // true by default as an optimistic "attached" value; clearing here
        // makes detached and unreachable nodes false.
        for node in &mut self.nodes {
            node.set_in_document(false);
            node.set_inline_svg_content(false);
            node.set_inline_svg_root(false);
        }
        // Step 2: Set bits for nodes reachable from the Document root by DFS.
        //
        // Comment /
        // ProcessingInstruction nodes are unrendered in the flat tree, so keep
        // their `IS_IN_DOCUMENT` bits cleared even when reachable. The
        // TaffyChildIter is_in_document filter then skips them automatically;
        // cascade, paint, and stylesheet extraction use the same filter and
        // likewise avoid Comment/PI (the Node::is_in_document contract in
        // crates/raikiri-traits/src/dom.rs avoids scattered kind gates).
        // DocumentFragment is detached and unreachable by DFS, so its bit stays
        // cleared from step 1 without extra handling.
        let root = self.root_index();
        let mut stack: Vec<(usize, bool)> = vec![(root, false)];
        while let Some((id, in_svg_subtree)) = stack.pop() {
            let node = &mut self.nodes[id];
            let is_unrendered_by_kind = matches!(
                node.data,
                NodeData::Comment(_) | NodeData::ProcessingInstruction { .. }
            );
            node.set_in_document(!is_unrendered_by_kind);
            let is_svg_element = matches!(
                &node.data,
                NodeData::Element(element)
                    if element.tag_name.as_str() == "svg"
                        && element.namespace.as_deref() == Some(SVG_NAMESPACE)
            );
            let svg_subtree_here = in_svg_subtree || is_svg_element;
            node.set_inline_svg_content(svg_subtree_here);
            node.set_inline_svg_root(is_svg_element && !in_svg_subtree);
            // Borrow the child IDs directly to avoid a temporary Vec per parent.
            stack.extend(
                node.children
                    .iter()
                    .rev()
                    .map(|&child| (child, svg_subtree_here)),
            );
        }
        // Step 3: Mark the layout cache dirty because Taffy's effective child
        // tree may have changed.
        self.invalidate_layout_cache();
    }

    /// Borrow the node at arena index `id`, or return `None` if out of range.
    ///
    /// Equivalent to blitz-dom's `BaseDocument::get_node`. This wraps O(1)
    /// `Vec::get` for the hot path raikiri-paint calls per node while walking.
    pub fn get_node(&self, id: usize) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// Return an element's namespace URI, treating an omitted HTML namespace as XHTML.
    pub fn element_namespace_uri(&self, id: usize) -> Option<&str> {
        let NodeData::Element(element) = &self.nodes.get(id)?.data else {
            return None;
        };
        Some(element.namespace.as_deref().unwrap_or(XHTML_NAMESPACE_URI))
    }

    /// Read a null-namespace attribute, applying HTML's ASCII-case-insensitive
    /// lookup rule to HTML-namespace elements only.
    pub fn element_attribute(&self, id: usize, name: &str) -> Option<&str> {
        let node = self.nodes.get(id)?;
        let NodeData::Element(element) = &node.data else {
            return None;
        };
        if element
            .namespace
            .as_deref()
            .is_none_or(|namespace| namespace == XHTML_NAMESPACE_URI)
            && name.bytes().any(|byte| byte.is_ascii_uppercase())
        {
            return node.attribute(&name.to_ascii_lowercase());
        }
        node.attribute(name)
    }

    /// Read a namespace-qualified attribute by namespace URI and local name.
    ///
    /// DOM `getAttributeNS` semantics: matching is exact, with no ASCII case
    /// folding, on both foreign and HTML-namespace elements. For example SVG
    /// `xlink:href` is `namespace = "http://www.w3.org/1999/xlink"`,
    /// `local = "href"`. Returns `None` for out-of-range ids, non-elements,
    /// and absent attributes. Renderer-neutral: the value is a plain string
    /// slice; see [`crate::node::Node::attribute_ns`] for the node-level
    /// accessor and [`Document::serialize_svg_subtree`] for whole-subtree XML
    /// source reconstruction.
    pub fn element_attribute_ns(&self, id: usize, namespace: &str, local: &str) -> Option<&str> {
        let node = self.nodes.get(id)?;
        node.attribute_ns(namespace, local)
    }

    /// Whether `id` is an HTML `<canvas>` element (HTML Standard §4.12.5).
    ///
    /// Matches the HTML namespace (the parser's `None` default and the
    /// explicit XHTML URI) with an ASCII case-insensitive tag comparison.
    /// Foreign-namespace `canvas` elements are not canvases.
    pub fn is_canvas_element(&self, id: usize) -> bool {
        let Some(node) = self.nodes.get(id) else {
            return false;
        };
        let NodeData::Element(element) = &node.data else {
            return false;
        };
        if !element.tag_name.eq_ignore_ascii_case("canvas") {
            return false;
        }
        element
            .namespace
            .as_deref()
            .is_none_or(|ns| ns == XHTML_NAMESPACE_URI)
    }

    /// Parse one canvas width/height content attribute (HTML Standard §4.12.5).
    ///
    /// Uses the rules for parsing non-negative integers: surrounding ASCII
    /// whitespace is ignored, an optional leading `+` is stripped, and the
    /// remainder must be ASCII digits. Returns `None` when parsing fails so
    /// the caller falls back to [`DEFAULT_CANVAS_SIZE`].
    pub(crate) fn parse_canvas_dimension(value: &str) -> Option<u32> {
        let trimmed = value.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r'));
        let digits = trimmed.strip_prefix('+').unwrap_or(trimmed);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // Strip leading zeros to keep `u32` parsing bounded; overlong digit
        // strings saturate rather than wrap.
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Some(0);
        }
        if digits.len() > 10 {
            return Some(u32::MAX);
        }
        digits
            .parse::<u64>()
            .ok()
            .map(|v| v.min(u64::from(u32::MAX)) as u32)
    }

    /// Current width/height of an HTML `<canvas>` element (HTML Standard §4.12.5).
    ///
    /// Missing or unparsable attributes fall back to `DEFAULT_CANVAS_SIZE`. Returns `None`
    /// for non-canvas nodes.
    pub fn canvas_size(&self, id: usize) -> Option<(u32, u32)> {
        if !self.is_canvas_element(id) {
            return None;
        }
        let node = self.nodes.get(id)?;
        let width = node
            .attribute("width")
            .and_then(Self::parse_canvas_dimension)
            .unwrap_or(DEFAULT_CANVAS_SIZE.0);
        let height = node
            .attribute("height")
            .and_then(Self::parse_canvas_dimension)
            .unwrap_or(DEFAULT_CANVAS_SIZE.1);
        Some((width, height))
    }

    /// Borrow a canvas bitmap, if its pixels have been materialized.
    pub fn canvas_bitmap_ref(&self, id: usize) -> Option<&crate::node::CanvasBitmap> {
        let node = self.nodes.get(id)?;
        let NodeData::Element(element) = &node.data else {
            return None;
        };
        element.canvas_bitmap.as_deref()
    }

    /// Share an immutable snapshot of materialized canvas pixels.
    ///
    /// Later writes, replacement, and resizing preserve the snapshot. Keeping
    /// snapshots alive can retain old pixel buffers beyond the current canvas
    /// storage charged to this document's bitmap budget. Cloned documents share
    /// immutable pixels until a write separates them. Each document charges
    /// the full retained capacity, including shared spare capacity, to its
    /// own bitmap budget.
    pub fn canvas_bitmap_snapshot(&self, id: usize) -> Option<Arc<CanvasBitmap>> {
        let NodeData::Element(element) = &self.nodes.get(id)?.data else {
            return None;
        };
        Some(Arc::clone(&element.canvas_bitmap.as_ref()?.0))
    }

    /// Clone a canvas bitmap, if its pixels have been materialized.
    pub fn canvas_bitmap(&self, id: usize) -> Option<crate::node::CanvasBitmap> {
        self.canvas_bitmap_ref(id).cloned()
    }

    fn canvas_bytes_after_replacement(
        &mut self,
        id: usize,
        replacement_capacity: usize,
    ) -> Result<usize, CanvasBitmapError> {
        let document_capacity = if let Some(bytes) = self.canvas_bitmap_bytes.0 {
            bytes
        } else {
            let bytes = self
                .nodes
                .iter()
                .try_fold(0usize, |total, node| {
                    let capacity = match &node.data {
                        NodeData::Element(element) => element
                            .canvas_bitmap
                            .as_ref()
                            .map_or(0, |bitmap| bitmap.rgba.capacity()),
                        _ => 0,
                    };
                    total.checked_add(capacity)
                })
                .ok_or(CanvasBitmapError::DocumentLimitExceeded)?;
            self.canvas_bitmap_bytes.0 = Some(bytes);
            bytes
        };
        let old_capacity = self
            .canvas_bitmap_ref(id)
            .map_or(0, |bitmap| bitmap.rgba.capacity());
        let retained_bytes = document_capacity
            .checked_sub(old_capacity)
            .ok_or(CanvasBitmapError::InvalidRgbaLength)?;
        let total_bytes = retained_bytes
            .checked_add(replacement_capacity)
            .ok_or(CanvasBitmapError::DocumentLimitExceeded)?;
        if total_bytes > MAX_DOCUMENT_CANVAS_BITMAP_BYTES {
            return Err(CanvasBitmapError::DocumentLimitExceeded);
        }
        Ok(total_bytes)
    }

    /// Store a canvas bitmap, replacing any previous one.
    ///
    /// Bitmap storage never affects layout: the intrinsic size comes from
    /// the width/height attributes (see [`crate::image_resolve`]), not from
    /// this bitmap. Callers that changed the size must have updated the
    /// attributes first (see [`Document::set_element_attribute`], which
    /// clears the bitmap automatically). Invalid or over-limit storage is
    /// ignored; use [`Document::try_set_canvas_bitmap`] to observe failure.
    pub fn set_canvas_bitmap(&mut self, id: usize, bitmap: crate::node::CanvasBitmap) {
        let _ = self.try_set_canvas_bitmap(id, bitmap);
    }

    /// Try to store a bitmap matching the canvas's current dimensions, within
    /// the per-canvas and aggregate document memory limits.
    pub fn try_set_canvas_bitmap(
        &mut self,
        id: usize,
        bitmap: CanvasBitmap,
    ) -> Result<(), CanvasBitmapError> {
        let size = self.canvas_size(id).ok_or(CanvasBitmapError::NotCanvas)?;
        if size != (bitmap.width, bitmap.height) {
            return Err(CanvasBitmapError::SizeMismatch);
        }
        if !bitmap.rgba.is_empty() {
            let expected = CanvasBitmap::checked_rgba_len(bitmap.width, bitmap.height)?;
            if bitmap.rgba.len() != expected {
                return Err(CanvasBitmapError::InvalidRgbaLength);
            }
        }
        let total_bytes = self.canvas_bytes_after_replacement(id, bitmap.rgba.capacity())?;
        // cov:ignore: canvas_size above validated this live canvas slot, and no arena mutation occurs before this borrow.
        let Some(node) = self.nodes.get_mut(id) else {
            return Err(CanvasBitmapError::NotCanvas);
        };
        // cov:ignore: canvas_size above proved this slot is a canvas Element; no arena mutation occurs before this check.
        let NodeData::Element(element) = &mut node.data else {
            return Err(CanvasBitmapError::NotCanvas);
        };
        element.canvas_bitmap = Some(bitmap.into());
        self.canvas_bitmap_bytes.0 = Some(total_bytes);
        Ok(())
    }

    fn clear_canvas_bitmap_storage(&mut self, id: usize) {
        let _ = self.take_canvas_bitmap_storage(id);
    }

    fn take_canvas_bitmap_storage(&mut self, id: usize) -> Option<Arc<CanvasBitmap>> {
        let bitmap = self.nodes.get_mut(id).and_then(|node| {
            let NodeData::Element(element) = &mut node.data else {
                return None;
            };
            element.canvas_bitmap.take()
        });
        if let Some(bitmap) = &bitmap
            && let Some(document_capacity) = self.canvas_bitmap_bytes.0
        {
            self.canvas_bitmap_bytes.0 =
                Some(document_capacity.saturating_sub(bitmap.rgba.capacity()));
        }
        bitmap.map(|storage| storage.0)
    }

    fn try_create_canvas_bitmap(&mut self, id: usize) -> Result<(), CanvasBitmapError> {
        let (width, height) = self.canvas_size(id).ok_or(CanvasBitmapError::NotCanvas)?;
        let replacement_bytes = CanvasBitmap::checked_rgba_len(width, height)?;
        self.canvas_bytes_after_replacement(id, replacement_bytes)?;
        let bitmap = CanvasBitmap::try_cleared(width, height)?;
        self.try_set_canvas_bitmap(id, bitmap)
    }

    fn reset_canvas_bitmap_for_current_size(&mut self, id: usize) {
        self.clear_canvas_bitmap_storage(id);
        let _ = self.try_create_canvas_bitmap(id);
    }

    /// Ensure a bitmap matching the current width/height attributes exists,
    /// creating a transparent-black one when missing or size-mismatched.
    ///
    /// Returns the current size, `None` for non-canvas nodes, or an error if
    /// the bitmap cannot be materialized within resource limits.
    pub fn try_ensure_canvas_bitmap(
        &mut self,
        id: usize,
    ) -> Result<Option<(u32, u32)>, CanvasBitmapError> {
        let Some((width, height)) = self.canvas_size(id) else {
            return Ok(None);
        };
        let expected_bytes = match CanvasBitmap::checked_rgba_len(width, height) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.clear_canvas_bitmap_storage(id);
                return Err(error);
            }
        };
        if self.canvas_bitmap_ref(id).is_some_and(|bitmap| {
            bitmap.width == width && bitmap.height == height && bitmap.rgba.len() == expected_bytes
        }) {
            return Ok(Some((width, height)));
        }
        self.clear_canvas_bitmap_storage(id);
        self.try_create_canvas_bitmap(id)?;
        Ok(Some((width, height)))
    }

    /// Ensure a bitmap exists, returning `None` for non-canvas nodes or when
    /// resource limits prevent materialization. Use
    /// [`Document::try_ensure_canvas_bitmap`] to distinguish those cases.
    pub fn ensure_canvas_bitmap(&mut self, id: usize) -> Option<(u32, u32)> {
        self.try_ensure_canvas_bitmap(id).ok().flatten()
    }

    /// Fill `x, y, w, h` (in bitmap px, clipped to the bitmap) with `rgba`.
    ///
    /// Opaque fills overwrite; translucent fills composite source-over
    /// against the existing pixels. Returns `false` for non-canvas nodes or
    /// when resource limits prevent bitmap materialization.
    pub fn canvas_fill_rect(
        &mut self,
        id: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rgba: [u8; 4],
    ) -> bool {
        if rgba[3] == 0 {
            return self.ensure_canvas_bitmap(id).is_some();
        }
        let Some((cols, rows)) = self.canvas_clip_rect(id, x, y, w, h) else {
            return false;
        };
        if cols.is_empty() || rows.is_empty() {
            return true;
        }
        let bitmap = self.canvas_bitmap_for_write(id);
        let (sr, sg, sb, sa) = (
            u16::from(rgba[0]),
            u16::from(rgba[1]),
            u16::from(rgba[2]),
            u16::from(rgba[3]),
        );
        if sa == 255 {
            for row in rows {
                let start = ((row * bitmap.width + cols.start) as usize) * 4;
                let end = ((row * bitmap.width + cols.end) as usize) * 4;
                for pixel in bitmap.rgba[start..end].chunks_exact_mut(4) {
                    pixel.copy_from_slice(&rgba);
                }
            }
            return true;
        }
        let inv = 255 - sa;
        for row in rows {
            for col in cols.clone() {
                let off = ((row * bitmap.width + col) as usize) * 4;
                let dr = u16::from(bitmap.rgba[off]);
                let dg = u16::from(bitmap.rgba[off + 1]);
                let db = u16::from(bitmap.rgba[off + 2]);
                let da = u16::from(bitmap.rgba[off + 3]);
                // Source-over with non-premultiplied bytes, rounded.
                bitmap.rgba[off] = ((sr * sa + dr * inv + 127) / 255).min(255) as u8;
                bitmap.rgba[off + 1] = ((sg * sa + dg * inv + 127) / 255).min(255) as u8;
                bitmap.rgba[off + 2] = ((sb * sa + db * inv + 127) / 255).min(255) as u8;
                bitmap.rgba[off + 3] = ((sa * 255 + da * inv + 127) / 255).min(255) as u8;
            }
        }
        true
    }

    /// Composite `source` over the pixels of `x, y, w, h` (in bitmap px,
    /// clipped to the bitmap) with source-over on straight-alpha bytes.
    ///
    /// `source` is called with each covered pixel's bitmap column and row
    /// and returns the color to draw there, or `None` to leave the pixel
    /// unchanged. Returns `false` for non-canvas nodes or when resource
    /// limits prevent bitmap materialization.
    pub fn canvas_composite_rect(
        &mut self,
        id: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        mut source: impl FnMut(u32, u32) -> Option<[u8; 4]>,
    ) -> bool {
        let Some((cols, rows)) = self.canvas_clip_rect(id, x, y, w, h) else {
            return false;
        };
        if cols.is_empty() || rows.is_empty() {
            return true;
        }
        let bitmap = self.canvas_bitmap_for_write(id);
        for row in rows {
            for col in cols.clone() {
                let Some(color) = source(col, row) else {
                    continue;
                };
                let off = ((row * bitmap.width + col) as usize) * 4;
                let pixel: &mut [u8; 4] = (&mut bitmap.rgba[off..off + 4])
                    .try_into()
                    .expect("a pixel is four bytes");
                *pixel = source_over(color, *pixel);
            }
        }
        true
    }

    /// Clear `x, y, w, h` (in bitmap px, clipped) to transparent black.
    ///
    /// Unlike [`Document::canvas_fill_rect`] with a transparent color (which
    /// composites nothing), this overwrites the pixels outright per HTML
    /// Standard §4.12.5 `clearRect`. Returns `false` for non-canvas nodes or
    /// when resource limits prevent bitmap materialization.
    pub fn canvas_clear_rect(&mut self, id: usize, x: i32, y: i32, w: i32, h: i32) -> bool {
        let Some((cols, rows)) = self.canvas_clip_rect(id, x, y, w, h) else {
            return false;
        };
        if cols.is_empty() || rows.is_empty() {
            return true;
        }
        let bitmap = self.canvas_bitmap_for_write(id);
        for row in rows {
            let start = ((row * bitmap.width + cols.start) as usize) * 4;
            let end = ((row * bitmap.width + cols.end) as usize) * 4;
            bitmap.rgba[start..end].fill(0);
        }
        true
    }

    /// Materialize the bitmap of canvas `id` and clip `x, y, w, h` (in bitmap
    /// px) to it, returning the clipped column and row
    /// ranges. The ranges are empty when nothing of the rectangle remains.
    /// Returns `None` for non-canvas nodes or when resource limits prevent
    /// bitmap materialization.
    fn canvas_clip_rect(
        &mut self,
        id: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> Option<(std::ops::Range<u32>, std::ops::Range<u32>)> {
        self.ensure_canvas_bitmap(id)?;
        let bitmap = self.canvas_bitmap_ref(id)?;
        let clip = |start: i32, extent: i32, limit: u32| {
            let limit = i64::from(limit);
            let from = i64::from(start).clamp(0, limit) as u32;
            let to = (i64::from(start) + i64::from(extent)).clamp(0, limit) as u32;
            from..to.max(from)
        };
        let cols = clip(x, w, bitmap.width);
        let rows = clip(y, h, bitmap.height);
        Some((cols, rows))
    }

    fn canvas_bitmap_for_write(&mut self, id: usize) -> &mut CanvasBitmap {
        // Only called after successful materialization and clipping, without
        // intervening arena mutation.
        let storage = self.nodes[id]
            .data
            .as_element_mut()
            .and_then(|element| element.canvas_bitmap.as_mut())
            .expect("materialized canvas storage");
        let old_capacity = storage.rgba.capacity();
        let bitmap = Arc::make_mut(&mut storage.0);
        // Deep cloning can shrink spare capacity. Compare actual capacities
        // rather than Arc counts, which can race with Weak upgrades.
        if bitmap.rgba.capacity() != old_capacity {
            self.canvas_bitmap_bytes.0 = None;
        }
        bitmap
    }

    /// Arena ids of the HTML `<canvas>` elements under the root, in tree
    /// order.
    fn canvas_ids_in_tree_order(&self) -> Vec<usize> {
        self.preorder(self.root_index())
            .skip(1)
            .filter(|&index| self.is_canvas_element(index))
            .collect()
    }

    /// Clone materialized canvas bitmaps in tree order.
    ///
    /// Canvas bitmaps are not part of `innerHTML`, so a harness can collect
    /// them here and restore them onto a reparsed document in the same order.
    /// Unmaterialized transparent canvases carry only their dimensions.
    pub fn canvases_in_tree_order(&self) -> Vec<crate::node::CanvasBitmap> {
        let mut sidecar_bytes = 0usize;
        self.canvas_ids_in_tree_order()
            .into_iter()
            .map(|index| {
                let (width, height) = self.canvas_size(index).unwrap_or(DEFAULT_CANVAS_SIZE);
                match self.canvas_bitmap_ref(index) {
                    Some(bitmap)
                        if sidecar_bytes
                            .checked_add(bitmap.rgba.len())
                            .is_some_and(|total| total <= MAX_DOCUMENT_CANVAS_BITMAP_BYTES) =>
                    {
                        sidecar_bytes += bitmap.rgba.len();
                        bitmap.clone()
                    }
                    _ => CanvasBitmap::transparent(width, height),
                }
            })
            .collect()
    }

    /// Remove and return materialized canvas bitmaps in tree order.
    ///
    /// Unique pixel storage is moved; storage retained by another document or
    /// snapshot is copied to preserve those readers. This is intended for
    /// consumers that serialize a live document and then discard or replace
    /// it, such as the WPT reftest paint path.
    pub fn take_canvases_in_tree_order(&mut self) -> Vec<crate::node::CanvasBitmap> {
        self.canvas_ids_in_tree_order()
            .into_iter()
            .map(|index| {
                let (width, height) = self.canvas_size(index).unwrap_or(DEFAULT_CANVAS_SIZE);
                self.take_canvas_bitmap_storage(index)
                    .map(Arc::unwrap_or_clone)
                    .unwrap_or_else(|| CanvasBitmap::transparent(width, height))
            })
            .collect()
    }

    /// Restore cloned bitmaps collected by [`Document::canvases_in_tree_order`].
    ///
    /// Extra bitmaps are ignored; missing ones leave the parsed canvas blank
    /// (transparent). Prefer [`Document::set_canvases_in_tree_order_owned`]
    /// when the caller owns the sidecar and can transfer its pixel storage.
    pub fn set_canvases_in_tree_order(&mut self, bitmaps: &[crate::node::CanvasBitmap]) {
        self.set_canvases_in_tree_order_owned(bitmaps.to_vec());
    }

    /// Restore canvas bitmaps in tree order by moving their pixel storage.
    ///
    /// Extra bitmaps are ignored; missing ones leave the parsed canvas blank
    /// (transparent). Consumers that own the sidecar should prefer this over
    /// [`Document::set_canvases_in_tree_order`] to avoid copying pixel buffers.
    pub fn set_canvases_in_tree_order_owned(&mut self, bitmaps: Vec<crate::node::CanvasBitmap>) {
        for (id, bitmap) in self.canvas_ids_in_tree_order().into_iter().zip(bitmaps) {
            let _ = self.try_set_canvas_bitmap(id, bitmap);
        }
    }

    /// Serialize an inline SVG element and its subtree as a standalone XML
    /// source for rendering, retaining namespaces and current CSSOM sources.
    pub fn serialize_svg_subtree(&self, id: usize) -> Result<Option<String>, String> {
        const SVG_NS: &str = "http://www.w3.org/2000/svg";
        const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
        const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

        enum Task {
            Node(usize),
            End(String),
        }

        let Some(root) = self.nodes.get(id) else {
            return Ok(None);
        };
        let NodeData::Element(root_element) = &root.data else {
            return Ok(None);
        };
        if root_element.tag_name.as_str() != "svg"
            || root_element.namespace.as_deref() != Some(SVG_NS)
        {
            return Ok(None);
        }

        let mut output = String::new();
        let mut pending = vec![Task::Node(id)];
        while let Some(task) = pending.pop() {
            match task {
                Task::End(name) => {
                    output.push_str("</");
                    output.push_str(&name);
                    output.push('>');
                }
                Task::Node(node_id) => {
                    let Some(node) = self.nodes.get(node_id) else {
                        return Err(format!("SVG subtree node {node_id} is out of range"));
                    };
                    match &node.data {
                        NodeData::Element(element) => {
                            let name = qualified_name(
                                element.prefix.as_deref(),
                                element.tag_name.as_str(),
                            );
                            if !is_valid_xml_name(element.tag_name.as_str())
                                || element
                                    .prefix
                                    .as_deref()
                                    .is_some_and(|prefix| !is_valid_xml_name(prefix))
                            {
                                return Err(format!("invalid SVG element name on node {node_id}"));
                            }
                            output.push('<');
                            output.push_str(&name);
                            let mut namespace_bindings = HashMap::new();
                            if let Some(namespace) = element.namespace.as_deref() {
                                let prefix = element.prefix.as_deref().unwrap_or("");
                                namespace_bindings.insert(prefix.to_owned(), namespace.to_owned());
                                let declaration = element.prefix.as_deref().map_or_else(
                                    || "xmlns".to_owned(),
                                    |prefix| format!("xmlns:{prefix}"),
                                );
                                output.push(' ');
                                output.push_str(&declaration);
                                output.push_str("=\"");
                                push_xml_escaped(&mut output, namespace, true);
                                output.push('"');
                            } else {
                                output.push_str(" xmlns=\"\"");
                            }

                            let mut generated_prefix = 0usize;
                            for attribute in &element.attributes {
                                if attribute.namespace.as_deref() == Some(XMLNS_NS)
                                    || (attribute.namespace.is_none()
                                        && attribute.local.as_str() == "style")
                                {
                                    continue;
                                }
                                if !is_valid_xml_name(attribute.local.as_str()) {
                                    return Err(format!(
                                        "invalid SVG attribute name {:?} on node {node_id}",
                                        attribute.local
                                    ));
                                }
                                let attribute_name = match attribute.namespace.as_deref() {
                                    None => attribute.local.to_string(),
                                    Some(XML_NS) => format!("xml:{}", attribute.local),
                                    Some(namespace) => {
                                        let source_prefix = attribute.prefix.as_deref();
                                        let prefix = match source_prefix {
                                            Some(prefix)
                                                if namespace_bindings
                                                    .get(prefix)
                                                    .is_none_or(|bound| bound == namespace) =>
                                            {
                                                prefix.to_owned()
                                            }
                                            _ => loop {
                                                generated_prefix += 1;
                                                let candidate =
                                                    format!("_raikiri_ns{generated_prefix}");
                                                if !namespace_bindings.contains_key(&candidate) {
                                                    break candidate;
                                                }
                                            },
                                        };
                                        if !is_valid_xml_name(&prefix) {
                                            return Err(format!(
                                                "invalid SVG attribute prefix {prefix:?} on node {node_id}"
                                            ));
                                        }
                                        if !namespace_bindings.contains_key(&prefix) {
                                            namespace_bindings
                                                .insert(prefix.clone(), namespace.to_owned());
                                            let declaration = format!("xmlns:{prefix}");
                                            output.push(' ');
                                            output.push_str(&declaration);
                                            output.push_str("=\"");
                                            push_xml_escaped(&mut output, namespace, true);
                                            output.push('"');
                                        }
                                        format!("{prefix}:{}", attribute.local)
                                    }
                                };
                                output.push(' ');
                                output.push_str(&attribute_name);
                                output.push_str("=\"");
                                push_xml_escaped(&mut output, attribute.value.as_str(), true);
                                output.push('"');
                            }
                            if let Some(style) = &element.inline_style {
                                output.push_str(" style=\"");
                                push_xml_escaped(&mut output, style.as_str(), true);
                                output.push('"');
                            }
                            output.push('>');
                            pending.push(Task::End(name));
                            if let Some(source) = self.stylesheet_source(node_id) {
                                push_xml_escaped(&mut output, source, false);
                            } else {
                                pending.extend(node.children.iter().rev().copied().map(Task::Node));
                            }
                        }
                        NodeData::Text(text) => {
                            push_xml_escaped(&mut output, text.text_content.as_str(), false);
                        }
                        NodeData::Document | NodeData::Comment(_) => {}
                        NodeData::ProcessingInstruction { .. } | NodeData::DocumentFragment => {}
                    }
                }
            }
        }
        Ok(Some(output))
    }

    pub(crate) fn set_initial_containing_block(&mut self, node: Node) -> usize {
        self.box_style_data
            .invalidate_key(crate::node::arena::BoxKey::InitialContainingBlock);
        self.layout_cache_context.publish_metadata();
        self.nodes.set_initial_containing_block(node)
    }

    pub(crate) fn set_anonymous_tables(&mut self, boxes: Vec<Node>) {
        self.box_style_data.invalidate_anonymous_tables();
        self.layout_cache_context.publish_metadata();
        self.nodes.set_anonymous_tables(boxes);
    }

    pub(crate) fn set_anonymous_cells(&mut self, boxes: Vec<Node>) {
        self.box_style_data.invalidate_anonymous_cells();
        self.layout_cache_context.publish_metadata();
        self.nodes.set_anonymous_cells(boxes);
    }

    pub(crate) fn set_box_properties(
        &mut self,
        key: usize,
        display: raikiri_style::property::DisplayValue,
        position: raikiri_style::property::PositionValue,
    ) {
        if self.nodes[key].display() != display || self.nodes[key].position() != &position {
            let box_key = self.nodes.box_key(key).expect("box key has a node");
            self.box_style_data.invalidate_key(box_key);
        }
        self.nodes[key].set_box_properties(display, position);
    }

    #[cfg(test)]
    pub(crate) fn set_display(
        &mut self,
        key: usize,
        display: raikiri_style::property::DisplayValue,
    ) {
        let position = self.nodes[key].position().clone();
        self.set_box_properties(key, display, position);
    }

    /// Total number of nodes in the arena, including the Document root.
    ///
    /// Used by raikiri-paint and other callers to detect violations of
    /// `cascade.computed.len() == doc.node_count()` early, and by doctests and
    /// smoke tests.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Release the room the node arena keeps for nodes not yet added. A
    /// parser grows the arena one node at a time, which can leave room for
    /// as many nodes again; call this once the tree is complete.
    pub fn shrink_node_storage(&mut self) {
        self.nodes.shrink_to_fit();
    }

    /// Associate a restored window's arena entries with their original source nodes.
    #[doc(hidden)]
    pub fn set_window_source_ids(&mut self, source: Vec<usize>) {
        self.install_window_ids(source, false);
    }

    /// Copy a subset in document order, keeping its indices in the original
    /// layout. Table windows already have a separate external ID mapping.
    #[doc(hidden)]
    pub fn extract_continuation(&self, source: Vec<usize>) -> Option<Self> {
        if self.has_window_ids() || source.first() != Some(&self.root) {
            return None;
        }
        let mut copy = self.extract_nodes(&source);
        copy.install_window_ids(source, true);
        Some(copy)
    }

    #[doc(hidden)]
    pub fn has_window_ids(&self) -> bool {
        self.window_source_ids.is_some()
    }

    #[doc(hidden)]
    pub fn is_continuation_window(&self) -> bool {
        self.window_source_ids
            .as_ref()
            .is_some_and(|ids| ids.continuation)
    }

    fn install_window_ids(&mut self, source: Vec<usize>, continuation: bool) {
        assert_eq!(source.len(), self.node_count());
        let local = source
            .iter()
            .enumerate()
            .map(|(local, &id)| (id, local))
            .collect();
        self.window_source_ids = Some(Arc::new(WindowSourceIds {
            source,
            local,
            continuation,
        }));
    }

    /// Translate a window arena entry to its original source node.
    #[doc(hidden)]
    pub fn source_node_index(&self, local: usize) -> Option<usize> {
        match &self.window_source_ids {
            Some(ids) => ids.source.get(local).copied(),
            None => (local < self.node_count()).then_some(local),
        }
    }

    /// Resolve a source node in the current window.
    #[doc(hidden)]
    pub fn local_node_index(&self, source: usize) -> Option<usize> {
        match &self.window_source_ids {
            Some(ids) => ids.local.get(&source).copied(),
            None => (source < self.node_count()).then_some(source),
        }
    }

    /// Arena index of the Document root (always 0).
    ///
    /// Inherent counterpart of the `Dom::root_id()` trait method; callable
    /// directly on `&Document` without importing the trait. The `root_index`
    /// name distinguishes its `usize` return type from the trait method's
    /// `NodeId` newtype.
    pub fn root_index(&self) -> usize {
        self.root
    }

    /// Arena index of the document element, excluding detached fragments and
    /// layout-only boxes. Source DOM parent and child links determine it.
    pub fn document_element_index(&self) -> Option<usize> {
        self.nodes[self.root].children.iter().copied().find(|&id| {
            self.get_node(id)
                .is_some_and(|node| node.kind() == raikiri_traits::NodeKind::Element)
        })
    }

    /// Mark the layout cache dirty after a tree mutation. The next
    /// `compute_child_layout` advances the document generation lazily. Each
    /// mutation batch invalidates cache stamps in O(1).
    pub(crate) fn invalidate_layout_cache(&mut self) {
        self.box_style_data.invalidate_source();
        self.page_projection.clear();
        self.inline_svg_cache.clear();
        self.counter_snapshot_cache.take();
        self.compact_counter_snapshot_cache.take();
        self.drop_retained_paragraphs();
        self.oof_coordinates.clear();
        self.fixed_static_page_origins.clear();
        self.layout_dirty = true;
    }

    // ─── stylesheets ───────────────────

    /// Associate a stylesheet with the Document.
    ///
    /// - Parsing is deferred and batched in the cascade phase.
    /// - Call order determines cascade source_order within the same `kind`.
    /// - `Cow<'static, str>` retains static &str values such as bundled UA CSS
    ///   by borrowing them, without allocation. A consumer-provided `String`
    ///   is stored as Cow::Owned.
    pub fn add_stylesheet(&mut self, source: impl Into<Cow<'static, str>>, kind: StylesheetKind) {
        self.stylesheets.push((source.into(), kind));
    }

    /// Iterate over all currently associated stylesheets as `(source, kind)`
    /// tuples, in `add_stylesheet` call order.
    ///
    /// Intended for the cascade orchestrator (raikiri umbrella) when it builds
    /// the RuleTree.
    pub fn stylesheets(&self) -> impl Iterator<Item = (&str, StylesheetKind)> + '_ {
        self.stylesheets
            .iter()
            .map(|(cow, kind)| (cow.as_ref(), *kind))
    }

    // ─── quirks mode ───────────────────

    /// Set this Document's HTML5 quirks mode. During `finish()`, the raikiri-html
    /// parse sink writes the value received from html5ever's
    /// `TreeSink::set_quirks_mode` callback here (see `RaikiriTreeSink::finish`).
    pub fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks_mode = mode;
    }

    /// This Document's HTML5 quirks mode. A manually constructed `Document`
    /// (in test or setup code that does not parse HTML) retains
    /// [`QuirksMode::NoQuirks`]. The `quirks_mode()` override in
    /// `impl raikiri_style::StyleDom for Document` converts this value to
    /// `StyleQuirksMode` and passes it to cascade (`dom_impl.rs`).
    pub fn quirks_mode(&self) -> QuirksMode {
        self.quirks_mode
    }

    /// Set the output whose fragmentation layout follows where Chromium
    /// fragments differently when it prints a document and when it shows it
    /// on screen. [`MediaType::Print`](raikiri_style::MediaType::Print), the
    /// default, cuts a scroll container that holds only blocks at a column
    /// end, as printed columns do, and places one that holds lines or other
    /// content whole; [`MediaType::Screen`](raikiri_style::MediaType::Screen)
    /// places every scroll container whole in one column, as screen columns
    /// do. Page breaks are printed ones either way. This setting is apart
    /// from the media that the cascade matches media queries against. The
    /// HTML layout entry point sets it from its layout configuration.
    pub fn set_fragmentation_media(&mut self, media: raikiri_style::MediaType) {
        if self.fragmentation_media != media {
            self.fragmentation_media = media;
            self.layout_dirty = true;
        }
    }

    /// The output whose fragmentation layout follows (see
    /// [`Document::set_fragmentation_media`]).
    pub fn fragmentation_media(&self) -> raikiri_style::MediaType {
        self.fragmentation_media
    }

    /// Set the counters that `target-counter()` and `target-counters()` read
    /// at the elements their URLs name, as an earlier layout of this document
    /// found them. Without values these functions generate nothing.
    pub fn set_target_values(&mut self, values: Option<std::sync::Arc<crate::TargetValues>>) {
        if self.target_values != values {
            self.target_values = values;
            // Generated text can change without a new element cascade.
            self.drop_retained_paragraphs();
            self.layout_dirty = true;
        }
    }

    /// The values set with [`Document::set_target_values`].
    pub fn target_values(&self) -> Option<&crate::TargetValues> {
        self.target_values.as_deref()
    }

    pub(crate) fn shared_target_values(&self) -> Option<&std::sync::Arc<crate::TargetValues>> {
        self.target_values.as_ref()
    }

    // ─── base URL ───────────────────

    /// Set the document base URL. The raikiri-html parse sets the effective
    /// base: the `<base href>` resolved against the caller's base URL.
    pub fn set_base_url(&mut self, base_url: Option<url::Url>) {
        self.base_url = base_url;
        self.note_base_url_change();
    }

    /// The document base URL. `None` for a document parsed without a base
    /// URL or `<base href>`, and for a manually constructed `Document`.
    pub fn base_url(&self) -> Option<&url::Url> {
        self.base_url.as_ref()
    }

    /// The document base URL computed from the current tree rather than
    /// recorded at parse time, so a script that adds, changes, or removes
    /// `<base href>` is seen (HTML "document base URL"): the first HTML
    /// `<base>` with an `href` in tree order, parsed against `document_url`;
    /// `document_url` itself when there is none, or when that `href` does
    /// not parse or names a `data:` or `javascript:` URL, which the parser
    /// also refuses as a base.
    ///
    /// Spec: <https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url>
    pub fn live_base_url(&self, document_url: Option<&url::Url>) -> Option<url::Url> {
        #[cfg(any(test, feature = "base-url-diagnostics"))]
        if crate::base_url_diagnostics::enabled() {
            return self.live_base_url_impl::<true>(document_url);
        }
        self.live_base_url_impl::<false>(document_url)
    }

    fn live_base_url_impl<const COUNT: bool>(
        &self,
        document_url: Option<&url::Url>,
    ) -> Option<url::Url> {
        let mut meter = crate::base_url_diagnostics::Meter::<COUNT>::new();
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if COUNT {
                meter.work.node_visits += 1;
            }
            let Some(node) = self.nodes.get(id) else {
                continue; // cov:ignore: children always hold valid arena indices.
            };
            if node.tag_name() == Some("base")
                && self.element_namespace_uri(id) == Some(XHTML_NAMESPACE_URI)
                && let Some(href) = self.element_attribute(id, "href")
            {
                return url::Url::options()
                    .base_url(document_url)
                    .parse(href)
                    .ok()
                    .filter(|url| !matches!(url.scheme(), "data" | "javascript"))
                    .or_else(|| document_url.cloned());
            }
            stack.extend(node.children.iter().rev());
        }
        document_url.cloned()
    }
}

/// Porter-Duff source-over of straight-alpha RGBA8 `source` onto
/// `destination` (Compositing and Blending 1 §9.1.4), rounded to the
/// nearest byte.
fn source_over(source: [u8; 4], destination: [u8; 4]) -> [u8; 4] {
    let source_alpha = u32::from(source[3]);
    if source_alpha == 255 {
        return source;
    }
    if source_alpha == 0 {
        return destination;
    }
    // Alphas scaled by 255, so `out_alpha` is in 255² units.
    let backdrop_alpha = u32::from(destination[3]) * (255 - source_alpha);
    let out_alpha = source_alpha * 255 + backdrop_alpha;
    let mut out = [0u8; 4];
    for channel in 0..3 {
        let premultiplied = u32::from(source[channel]) * source_alpha * 255
            + u32::from(destination[channel]) * backdrop_alpha;
        out[channel] = ((premultiplied + out_alpha / 2) / out_alpha).min(255) as u8;
    }
    out[3] = ((out_alpha + 127) / 255).min(255) as u8;
    out
}

/// The entries of `map` for `nodes`, keyed by position in `nodes`.
/// The content-box size of an element whose `width` and `height` are fixed
/// lengths, if both are.
fn fixed_content_size(cv: &raikiri_style::ComputedValues) -> Option<(f64, f64)> {
    use raikiri_style::property::BoxSizing;
    use raikiri_style::resolve::ComputedLengthPercentageOrAuto as Size;
    let (Size::Px(width), Size::Px(height)) = (&cv.width, &cv.height) else {
        return None;
    };
    let (mut width, mut height) = (*width, *height);
    if cv.box_sizing == BoxSizing::BorderBox {
        let edge = |padding: &raikiri_style::resolve::ComputedPadding,
                    border: &raikiri_style::resolve::ComputedBorder| {
            padding.resolve(0.0) + border.width().px()
        };
        width -=
            edge(&cv.padding.left, &cv.border.left) + edge(&cv.padding.right, &cv.border.right);
        height -=
            edge(&cv.padding.top, &cv.border.top) + edge(&cv.padding.bottom, &cv.border.bottom);
    }
    (width > 0.0 && height > 0.0).then_some((f64::from(width), f64::from(height)))
}

fn remap_keys<V: Clone>(
    map: &std::collections::HashMap<usize, V>,
    nodes: &[usize],
) -> std::collections::HashMap<usize, V> {
    if map.is_empty() {
        return Default::default();
    }
    nodes
        .iter()
        .enumerate()
        .filter_map(|(new, old)| map.get(old).map(|value| (new, value.clone())))
        .collect()
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;

impl Document {
    /// The decoded `shape-outside` image of the float `element` and its
    /// natural dimensions, if one was prepared.
    pub(crate) fn shape_image(
        &self,
        element: usize,
    ) -> Option<(
        &raikiri_traits::DecodedImage,
        raikiri_traits::ImageIntrinsicSize,
    )> {
        self.shape_images
            .get(&element)
            .map(|(image, natural)| (&**image, *natural))
    }

    /// Prepare image markers and the images of in-flow `::before` and
    /// `::after` content before layout from already resolved pixels.
    /// A failed marker image keeps the text fallback; explicit `::marker`
    /// content wins. A failed content image represents nothing (CSS Content 3
    /// §2.2). Retained pixel allocations share a 128 MiB document budget.
    pub fn prepare_list_marker_images(
        &mut self,
        cascade: &raikiri_style::CascadeResult,
        source: &dyn raikiri_traits::ImagePixelSource,
        base_url: Option<&url::Url>,
    ) {
        self.prepare_list_marker_images_with_budget(
            cascade,
            source,
            base_url,
            MAX_DOCUMENT_LIST_MARKER_IMAGE_BYTES,
        );
    }

    fn prepare_list_marker_images_with_budget(
        &mut self,
        cascade: &raikiri_style::CascadeResult,
        source: &dyn raikiri_traits::ImagePixelSource,
        base_url: Option<&url::Url>,
        mut remaining: u64,
    ) {
        // Paragraphs hold the sizes of these images as atomic inlines.
        self.drop_retained_paragraphs();
        self.list_marker_images.clear();
        self.content_images.clear();
        self.shape_images.clear();
        let mut variants =
            HashMap::<(url::Url, u32, u32), Arc<raikiri_traits::DecodedImage>>::new();
        let mut allocations = std::collections::HashSet::new();
        // A variant is decoded once per URL and size; every distinct
        // allocation is charged against the shared budget.
        let mut decode = |url: &url::Url, size: raikiri_traits::ImageRasterSize| {
            let key = (url.clone(), size.width.to_bits(), size.height.to_bits());
            if let Some(image) = variants.get(&key) {
                return Some(Arc::clone(image));
            }
            let image = source.get_decoded_at_size(url, size, Some(remaining))?;
            if image.width == 0 || image.height == 0 {
                return None;
            }
            let allocation = Arc::as_ptr(&image);
            if !allocations.contains(&allocation) {
                // Sources may ignore the requested limit or reserve extra capacity.
                let bytes = image.rgba.capacity() as u64;
                if bytes > remaining {
                    return None;
                }
                remaining -= bytes;
                allocations.insert(allocation);
            }
            variants.insert(key, Arc::clone(&image));
            Some(image)
        };
        for (element, cv) in cascade.computed.iter().enumerate() {
            if !crate::generated_content::marker_is_enabled(cascade, element)
                || cascade
                    .pseudo
                    .get(&(
                        raikiri_style::StyleNodeId::new(element as u64),
                        raikiri_style::PseudoElem::Marker,
                    ))
                    .is_some_and(|marker| !marker.content.is_empty())
            {
                continue;
            }
            let Some(raw) = cv.list_style_image.url() else {
                continue;
            };
            let Some(url) = crate::image_url::authored_image_url(raw, base_url) else {
                continue;
            };
            let Some(intrinsic) = source.intrinsic_size(&url) else {
                continue;
            };
            let intrinsic = intrinsic.at_density(cv.list_style_image.density());
            let em = cascade
                .pseudo
                .get(&(
                    raikiri_style::StyleNodeId::new(element as u64),
                    raikiri_style::PseudoElem::Marker,
                ))
                .map_or(cv, |style| style.as_ref())
                .font_size
                .0;
            let size = marker_image_size(intrinsic, em);
            let Some(image) = decode(&url, size) else {
                continue;
            };
            self.list_marker_images.insert(
                element,
                PreparedImage {
                    url,
                    pixels: image,
                    size,
                    object: raikiri_traits::PaintRect::new(0.0, 0.0, size.width, size.height),
                    raster: size,
                },
            );
        }
        // Content images in key order, so the budget is spent the same way on
        // every run.
        let mut pseudos: Vec<_> = cascade
            .pseudo
            .iter()
            .filter(|((_, pseudo), cv)| {
                matches!(
                    pseudo,
                    raikiri_style::PseudoElem::Before | raikiri_style::PseudoElem::After
                ) && cv.content.iter().any(|component| {
                    matches!(
                        component,
                        raikiri_style::property::ContentComponent::Image { .. }
                    )
                })
            })
            .filter_map(|(&(owner, pseudo), cv)| {
                Some((
                    usize::try_from(owner.0).ok()?,
                    pseudo == raikiri_style::PseudoElem::After,
                    pseudo,
                    cv,
                ))
            })
            .collect();
        pseudos.sort_by_key(|&(element, after, _, _)| (element, after));
        for (element, after, pseudo, cv) in pseudos {
            // Out-of-flow pseudo-elements and the floated ones that get no
            // float box are not laid out in lines, and those of elements in
            // `display: none` subtrees are not laid out at all, so their
            // images are not prepared.
            if !crate::generated_content::content_images_are_placed(self, cascade, element, pseudo)
            {
                continue;
            }
            let urls = cv.content.iter().filter_map(|component| match component {
                raikiri_style::property::ContentComponent::Image { url, density } => {
                    Some((url, *density))
                }
                _ => None,
            });
            let replacement = cv.content.len() == 1;
            for (index, (raw, density)) in urls
                .enumerate()
                .take(crate::generated_content::MAX_GENERATED_IMAGES)
            {
                let Some(url) = crate::image_url::authored_image_url(raw, base_url) else {
                    continue;
                };
                let Some(intrinsic) = source.intrinsic_size(&url) else {
                    continue;
                };
                let intrinsic = intrinsic.at_density(density);
                let size = content_image_size(intrinsic, replacement.then_some(cv));
                if !(size.width > 0.0 && size.height > 0.0) {
                    continue;
                }
                // An image alone in the list replaces its pseudo-element, so
                // `object-fit` and `object-position` place it in the box (CSS
                // Content 3 §2.1, CSS Images 3 §5.5).
                let object = if replacement {
                    crate::image_geometry::object_image_rect(
                        (0.0, 0.0, f64::from(size.width), f64::from(size.height)),
                        intrinsic,
                        cv.object_fit,
                        &cv.object_position,
                    )
                    .map(|(x, y, width, height)| {
                        raikiri_traits::PaintRect::new(
                            x as f32,
                            y as f32,
                            width as f32,
                            height as f32,
                        )
                    })
                    .filter(|rect| {
                        [rect.x, rect.y, rect.width, rect.height]
                            .into_iter()
                            .all(f32::is_finite)
                            && rect.width > 0.0
                            && rect.height > 0.0
                    })
                } else {
                    None
                }
                .unwrap_or(raikiri_traits::PaintRect::new(
                    0.0,
                    0.0,
                    size.width,
                    size.height,
                ));
                // `object-fit: cover` or `none` can make the object far
                // larger than its box, which clips it. When that raster does
                // not fit the budget, the image is requested again at the
                // area of its visible part so its existence does not depend
                // on the clipped part.
                let object_area = f64::from(object.width) * f64::from(object.height);
                let visible = |start: f32, length: f32, limit: f32| {
                    f64::from(((start + length).min(limit) - start.max(0.0)).max(0.0))
                };
                let visible_area = visible(object.x, object.width, size.width)
                    * visible(object.y, object.height, size.height);
                let full = raikiri_traits::ImageRasterSize {
                    width: object.width,
                    height: object.height,
                };
                let Some((image, raster)) =
                    decode(&url, full).map(|image| (image, full)).or_else(|| {
                        (object_area > visible_area).then_some(())?;
                        let scale = (visible_area / object_area).sqrt() as f32;
                        let (mut width, mut height) = (object.width * scale, object.height * scale);
                        // A side under a pixel takes one, and the other keeps
                        // the visible area rather than the aspect ratio, so
                        // an extreme ratio does not grow the raster again.
                        let area = visible_area as f32;
                        if height < 1.0 {
                            (width, height) = (area.min(object.width), 1.0);
                        } else if width < 1.0 {
                            (width, height) = (1.0, area.min(object.height));
                        }
                        let bounded = raikiri_traits::ImageRasterSize {
                            width: width.max(1.0),
                            height: height.max(1.0),
                        };
                        decode(&url, bounded).map(|image| (image, bounded))
                    })
                else {
                    continue;
                };
                Arc::make_mut(self.content_images.entry(element).or_default()).insert(
                    (after, index),
                    PreparedImage {
                        url,
                        pixels: image,
                        size,
                        object,
                        raster,
                    },
                );
            }
        }
        // The image of a float's `shape-outside` is decoded at its concrete
        // object size against the default object size; layout sizes it
        // against the float's content box (CSS Shapes 1 §4.1).
        for (element, cv) in cascade.computed.iter().enumerate() {
            let mut request = || {
                use raikiri_style::property::{FloatValue, ShapeOutside};
                let ShapeOutside::Image(image) = &cv.shape_outside else {
                    return None;
                };
                (cv.float != FloatValue::None).then_some(())?;
                let url = image
                    .url()
                    .and_then(|raw| crate::image_url::authored_image_url(raw, base_url))?;
                let intrinsic = source.intrinsic_size(&url)?.at_density(image.density());
                // A missing natural dimension comes from the ratio or the
                // default object size (CSS Images 3 §5.3): the float's
                // content box when its size is fixed, so that an image with
                // no viewBox keeps its lengths.
                let (width, height) = crate::image_geometry::default_sized_object(
                    intrinsic,
                    fixed_content_size(cv).unwrap_or((
                        f64::from(crate::image_geometry::DEFAULT_OBJECT_SIZE.0),
                        f64::from(crate::image_geometry::DEFAULT_OBJECT_SIZE.1),
                    )),
                );
                let size = raikiri_traits::ImageRasterSize {
                    width: (width as f32).max(1.0),
                    height: (height as f32).max(1.0),
                };
                decode(&url, size).map(|pixels| (pixels, intrinsic))
            };
            if let Some(image) = request() {
                self.shape_images.insert(element, image);
            }
        }
        // The first page's margin boxes can show images too. Boxes of other
        // pages are prepared by whoever loads their images.
        self.prepare_margin_box_images(&cascade.page, source, base_url);
        self.layout_dirty = true;
        self.oof_coordinates.clear();
        self.fixed_static_page_origins.clear();
    }

    /// Pixels of image `index` (counted among the images of the `content`
    /// list) of the `::before` or `::after` of `element`, prepared by
    /// [`Self::prepare_list_marker_images`]. `None` for an image that
    /// represents nothing.
    pub fn content_image(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<&raikiri_traits::DecodedImage> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| image.pixels.as_ref())
    }

    /// Shared pixels of [`Self::content_image`], so a painter can retain
    /// the prepared raster without copying its pixel buffer.
    pub fn content_image_shared(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<&std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| &image.pixels)
    }

    /// Absolute source URL retained with a prepared content image.
    pub fn content_image_url(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<&url::Url> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| &image.url)
    }

    /// CSS dimensions of a prepared content image, independent of raster
    /// rounding.
    pub fn content_image_size(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<raikiri_traits::ImageRasterSize> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| image.size)
    }

    /// Where the pixels of a prepared content image are drawn, relative to
    /// the origin of its box of [`Self::content_image_size`]: the whole box,
    /// or for an image that replaces its pseudo-element, the rectangle that
    /// `object-fit` and `object-position` give. Paint clips it to the box.
    pub fn content_image_object_rect(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<raikiri_traits::PaintRect> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| image.object)
    }

    /// The raster size the pixels of a prepared content image were
    /// requested at: the size of its [`Self::content_image_object_rect`],
    /// or a smaller one of the same aspect ratio when that raster did not
    /// fit the image budget. Request pixels at this size to get the same
    /// raster.
    pub fn content_image_raster_size(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<raikiri_traits::ImageRasterSize> {
        self.content_image_entry(element, pseudo, index)
            .map(|image| image.raster)
    }

    fn content_image_entry(
        &self,
        element: usize,
        pseudo: raikiri_style::PseudoElem,
        index: usize,
    ) -> Option<&PreparedImage> {
        let after = match pseudo {
            raikiri_style::PseudoElem::Before => false,
            raikiri_style::PseudoElem::After => true,
            _ => return None,
        };
        self.content_images.get(&element)?.get(&(after, index))
    }

    /// Pixels of a marker prepared by [`Self::prepare_list_marker_images`].
    pub fn list_marker_image(&self, element: usize) -> Option<&raikiri_traits::DecodedImage> {
        self.list_marker_images
            .get(&element)
            .map(|marker| marker.pixels.as_ref())
    }

    /// Shared pixels of [`Self::list_marker_image`], so a painter can retain
    /// the prepared raster without copying its pixel buffer.
    pub fn list_marker_image_shared(
        &self,
        element: usize,
    ) -> Option<&std::sync::Arc<raikiri_traits::DecodedImage>> {
        self.list_marker_images
            .get(&element)
            .map(|marker| &marker.pixels)
    }

    /// Absolute source URL retained with a prepared marker's pixels.
    pub fn list_marker_image_url(&self, element: usize) -> Option<&url::Url> {
        self.list_marker_images
            .get(&element)
            .map(|marker| &marker.url)
    }

    /// CSS dimensions of a prepared marker, independent of raster rounding.
    pub fn list_marker_image_size(
        &self,
        element: usize,
    ) -> Option<raikiri_traits::ImageRasterSize> {
        self.list_marker_images
            .get(&element)
            .map(|marker| marker.size)
    }
}

/// The used size of a content image. An image is an anonymous inline
/// replaced element (CSS Content 3 §2.2) sized from its natural dimensions
/// by the default sizing algorithm against the 300x150 default object size
/// (CSS Images 3 §4.3, §5.2). When the image is the whole `content` value it
/// replaces the pseudo-element itself, so `style`'s absolute `width` and
/// `height` size it as CSS 2.1 §10.3.2 and §10.6.2 size an inline replaced
/// element, and its absolute `min-*` and `max-*` sizes constrain it as
/// CSS 2.1 §10.4 and §10.7 constrain one.
pub(crate) fn content_image_size(
    intrinsic: raikiri_traits::ImageIntrinsicSize,
    style: Option<&raikiri_style::ComputedValues>,
) -> raikiri_traits::ImageRasterSize {
    use raikiri_style::ComputedLengthPercentageOrAuto as Length;
    const DEFAULT: (f32, f32) = crate::image_geometry::DEFAULT_OBJECT_SIZE;
    let valid = |value: f32| value.is_finite() && value > 0.0;
    let natural_width = intrinsic.width.filter(|value| valid(*value));
    let natural_height = intrinsic.height.filter(|value| valid(*value));
    let ratio = intrinsic
        .aspect_ratio
        .filter(|value| valid(*value))
        .or_else(|| natural_width.zip(natural_height).map(|(w, h)| w / h));
    let specified = |value: Option<&Length>| match value {
        Some(Length::Px(px)) if px.is_finite() && *px >= 0.0 => Some(*px),
        _ => None,
    };
    let width = specified(style.map(|style| &style.width));
    let height = specified(style.map(|style| &style.height));
    // A missing or non-absolute min is 0 and a missing max is none; a max
    // below its min is raised to the min.
    let min_width = specified(style.map(|style| &style.min_width)).unwrap_or(0.0);
    let min_height = specified(style.map(|style| &style.min_height)).unwrap_or(0.0);
    let max_width = specified(style.map(|style| &style.max_width))
        .unwrap_or(f32::INFINITY)
        .max(min_width);
    let max_height = specified(style.map(|style| &style.max_height))
        .unwrap_or(f32::INFINITY)
        .max(min_height);
    let clamp_width = |width: f32| width.min(max_width).max(min_width);
    let clamp_height = |height: f32| height.min(max_height).max(min_height);
    let (width, height) = match (width, height) {
        (Some(width), Some(height)) => (clamp_width(width), clamp_height(height)),
        (Some(width), None) => {
            let width = clamp_width(width);
            (
                width,
                clamp_height(
                    ratio.map_or(natural_height.unwrap_or(DEFAULT.1), |ratio| width / ratio),
                ),
            )
        }
        (None, Some(height)) => {
            let height = clamp_height(height);
            (
                clamp_width(
                    ratio.map_or(natural_width.unwrap_or(DEFAULT.0), |ratio| height * ratio),
                ),
                height,
            )
        }
        (None, None) => {
            let (width, height) = default_object_size(natural_width, natural_height, ratio);
            if ratio.is_some() && width > 0.0 && height > 0.0 {
                crate::image_geometry::constrain_with_ratio(
                    (width, height),
                    (min_width, max_width),
                    (min_height, max_height),
                )
            } else {
                (clamp_width(width), clamp_height(height))
            }
        }
    };
    raikiri_traits::ImageRasterSize { width, height }
}

/// The size of an image with neither `width` nor `height` from its natural
/// dimensions and ratio against the 300x150 default object size (CSS Images 3
/// §5.2).
fn default_object_size(
    natural_width: Option<f32>,
    natural_height: Option<f32>,
    ratio: Option<f32>,
) -> (f32, f32) {
    const DEFAULT: (f32, f32) = crate::image_geometry::DEFAULT_OBJECT_SIZE;
    match (natural_width, natural_height, ratio) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some(ratio)) => (width, width / ratio),
        (None, Some(height), Some(ratio)) => (height * ratio, height),
        (Some(width), None, None) => (width, DEFAULT.1),
        (None, Some(height), None) => (DEFAULT.0, height),
        // A contain constraint of the ratio against the default size.
        (None, None, Some(ratio)) => {
            if DEFAULT.0 / DEFAULT.1 > ratio {
                (DEFAULT.1 * ratio, DEFAULT.1)
            } else {
                (DEFAULT.0, DEFAULT.0 / ratio)
            }
        }
        (None, None, None) => DEFAULT,
    }
}

fn marker_image_size(
    intrinsic: raikiri_traits::ImageIntrinsicSize,
    em: f32,
) -> raikiri_traits::ImageRasterSize {
    let valid = |value: f32| value.is_finite() && value > 0.0;
    let width = intrinsic.width.filter(|value| valid(*value));
    let height = intrinsic.height.filter(|value| valid(*value));
    let ratio = intrinsic.aspect_ratio.filter(|value| valid(*value));
    let (width, height) = match (width, height, ratio) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some(ratio)) => (width, width / ratio),
        (None, Some(height), Some(ratio)) => (height * ratio, height),
        (None, None, Some(ratio)) => {
            let width = em.min(em * ratio);
            (width, width / ratio)
        }
        (Some(width), None, None) => (width, em),
        (None, Some(height), None) => (em, height),
        (None, None, None) => (em, em),
    };
    raikiri_traits::ImageRasterSize { width, height }
}

impl Document {
    /// Make `element` the focused element, or clear focus with `None`. The
    /// caller decides whether the element is focusable.
    pub fn set_focused_element(&mut self, element: Option<usize>) {
        self.focused = element;
        self.focus_hidden = false;
    }

    /// Whether the focused element indicates focus, matching
    /// `:focus-visible`. Moving focus makes it visible again; `focus()` with
    /// `focusVisible: false` hides it.
    ///
    /// Spec: <https://html.spec.whatwg.org/multipage/interaction.html#dom-focusoptions-focusvisible>
    pub fn set_focus_visible(&mut self, visible: bool) {
        self.focus_hidden = !visible;
    }

    /// The focused element when it indicates focus; see
    /// [`Document::set_focus_visible`].
    pub fn focus_visible_element(&self) -> Option<usize> {
        self.focused_element().filter(|_| !self.focus_hidden)
    }

    /// The focused element while it is an element in this document's tree.
    /// One removed from the tree no longer has focus (HTML "focus fixup"),
    /// so `:focus` stops matching it.
    ///
    /// Spec: <https://html.spec.whatwg.org/multipage/interaction.html#focus-fixup-rule>
    pub fn focused_element(&self) -> Option<usize> {
        let focused = self.focused?;
        if self.get_node(focused)?.kind() != crate::NodeKind::Element {
            return None;
        }
        let mut root = focused;
        while let Some(parent) = self.parent_of(root) {
            root = parent;
        }
        (root == self.root).then_some(focused)
    }

    /// Forget a stored focused element that has left the document, so
    /// inserting it again does not bring focus back without a `focus()`
    /// call (HTML removing steps). Call after every tree mutation.
    ///
    /// Spec: <https://html.spec.whatwg.org/multipage/infrastructure.html#dom-trees:focus-fixup-rule>
    pub fn fix_up_focus(&mut self) {
        if self.focused.is_some() && self.focused_element().is_none() {
            self.focused = None;
        }
    }

    /// Record `url` as the image `element` selected for its `src` value
    /// `src`. HTML resolves an `<img>` source once, when its request starts,
    /// so a later `<base href>` change does not move it to another resource;
    /// layout uses this URL for as long as `src` keeps that value.
    ///
    /// Spec: <https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-urls>
    pub fn select_image_url(&mut self, element: usize, src: &str, url: url::Url) {
        self.selected_image_urls
            .insert(element, (src.to_owned(), url));
    }

    /// The URL [`Document::select_image_url`] recorded for `element`, while
    /// its `src` still has the value it was selected for.
    pub fn selected_image_url(&self, element: usize) -> Option<&url::Url> {
        let src = self.get_node(element)?.attribute("src")?;
        self.selected_image_urls
            .get(&element)
            .filter(|(selected_for, _)| selected_for == src)
            .map(|(_, url)| url)
    }

    /// Absolute image URL resolved during the current layout pass.
    ///
    /// Source attributes remain unchanged. Absolute source URLs also work for
    /// native callers that supplied pixels without an intrinsic-size resolver.
    pub fn resolved_image_url(&self, element: usize) -> Option<url::Url> {
        let node = self.get_node(element)?;
        if node.tag_name() != Some("img") {
            return None;
        }
        let raw = node.attribute("src")?;
        self.resolved_image_urls
            .get(&element)
            .filter(|(source, _)| source == raw)
            .map(|(_, url)| url.clone())
            .or_else(|| url::Url::parse(raw).ok())
    }

    /// Take over the image URLs that `laid_out` parsed while it was laid
    /// out, so that laying this document out does not parse them again.
    ///
    /// Meant for a copy of `laid_out` made before its layout, whose nodes
    /// have the same indices. A URL is used only for an element whose
    /// `src` still reads the same, so a stale entry costs one parse and
    /// changes nothing; image sizes are not copied and are resolved anew.
    pub fn reuse_image_urls_of(&mut self, laid_out: &Document) {
        self.resolved_image_urls
            .clone_from(&laid_out.resolved_image_urls);
    }
}
