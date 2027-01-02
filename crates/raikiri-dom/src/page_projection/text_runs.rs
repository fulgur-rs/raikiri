//! Positioned glyph runs of the paragraphs on a page, for a painter that
//! draws text itself.

mod cell_line;
pub use cell_line::StandaloneCellLine;

use super::flow_pages::FlowPages;
use super::records::{FlowAxis, PageFragment, ProjectedTextRoot};
use crate::Document;
use crate::generated_content::generated_origin;
use crate::layout::dispatch::grid_baseline;
use crate::layout::{LineGlyph, PositionedLine, PositionedRun};
use crate::node::FormattingContext;
use raikiri_layout_style::values::{Float, Position};
use raikiri_style::property::{
    ColumnCountValue, CssColor, Direction, PositionValue, TextShadowColor,
};
use raikiri_style::resolve::ComputedLengthPercentageOrAuto;
use raikiri_style::{CascadeResult, ComputedValues, PseudoElem};
use raikiri_traits::{NodeId, NodeKind, PaintTransform};
use rustc_hash::FxHashMap;
use shodo::geometry::WritingMode;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct MarkerText {
    shaped: Arc<crate::StandaloneText>,
    offset_x: f32,
    /// Moves the marker's line down to the half-leading of the item's
    /// line height, so its baseline meets the item's first line.
    offset_y: f32,
    color: CssColor,
    shadows: Vec<TextShadow>,
    /// The one page that draws the marker: the page holding the middle of
    /// the line it aligns with, else the item's first page.
    page: Option<u32>,
    /// The flow origin of [`Self::page`].
    page_origin: Option<f32>,
    /// The middle of the item's first line from its border edge, when the
    /// marker is aligned with one.
    line_center: Option<f32>,
}

impl MarkerText {
    pub(super) fn page(&self) -> Option<u32> {
        self.page
    }

    /// Number of stable line identities in the prepared standalone marker.
    pub(super) fn line_count(&self) -> usize {
        self.shaped.lines().len()
    }

    /// Whether the page whose flow starts at `content_origin_y` is the one
    /// page that draws the marker. Unknown when the item has no fragment on
    /// any page.
    pub(super) fn is_on_page(&self, content_origin_y: f32) -> bool {
        self.page_origin
            .is_none_or(|origin| (origin - content_origin_y).abs() < 0.001)
    }

    /// The top of the marker's line for an item whose border edge is at
    /// `top` on a page whose content ends at `page_bottom`.
    ///
    /// The marker is drawn only on [`Self::page`], which holds the line it
    /// aligns with. When that line still starts on a later page, as when no
    /// page could be found for it, the marker stays at the bottom of this one
    /// rather than past its edge.
    pub(super) fn line_top(&self, top: f32, page_bottom: f32) -> f32 {
        let height = self
            .shaped
            .lines()
            .first()
            .map_or(0.0, |line| line.block_size());
        let aligned = top + self.offset_y;
        // The aligned line's page is decided by its middle, as it is for the
        // line itself; without one, by the marker's top.
        let next_page = match self.line_center {
            Some(center) => top + center >= page_bottom - 0.001,
            None => aligned >= page_bottom,
        };
        if next_page {
            (page_bottom - height).max(top)
        } else {
            aligned
        }
    }
}

impl fmt::Debug for MarkerText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MarkerText")
            .field("lines", &self.shaped.lines().len())
            .field("offset_x", &self.offset_x)
            .field("color", &self.color)
            .finish()
    }
}

pub(super) fn prepare_markers(
    document: &Document,
    cascade: &CascadeResult,
    roots: &[ProjectedTextRoot],
    pages: &[PageFragment],
) -> Result<BTreeMap<usize, MarkerText>, raikiri_traits::LayoutError> {
    let owners: Vec<_> = roots
        .iter()
        .filter_map(|root| {
            generated_origin(root.node)
                .filter(|(_, pseudo)| *pseudo == PseudoElem::Marker)
                .map(|(owner, _)| owner)
        })
        .collect();
    let mut markers = BTreeMap::new();
    if owners.is_empty() {
        return Ok(markers);
    }
    let snapshots = document
        .shared_compact_counter_snapshots(cascade)
        .map_err(
            |error| raikiri_traits::LayoutError::CounterSnapshotLimitExceeded {
                limit: error.limit,
                actual: error.actual,
            },
        )?;
    let mut first_pages = BTreeMap::new();
    for page in pages {
        for item in &page.items {
            if item.fragment_index == 0 {
                first_pages
                    .entry(item.node_id.0 as usize)
                    .or_insert((page.page_index, page.content_origin_y));
            }
        }
    }
    // The flow position of the marker of each owner whose marker is placed
    // once; `None` when it is placed more than once, as in columns.
    let mut marker_root_y: HashMap<usize, Option<f32>> = HashMap::new();
    for root in roots {
        if let Some((owner, PseudoElem::Marker)) = generated_origin(root.node) {
            marker_root_y
                .entry(owner)
                .and_modify(|y| *y = None)
                .or_insert(Some(root.y));
        }
    }
    // A flow that runs across the page keeps the marker on its first page.
    let flow = pages
        .iter()
        .all(|page| page.flow_axis == FlowAxis::Y)
        .then(|| FlowPages::new(pages));
    for owner in owners {
        let node = &document.nodes[owner];
        let layout = node.layout;
        // Only a usable image replaces the list-style-type text fallback.
        if document.list_marker_image(owner).is_some() {
            continue;
        }
        if !node.children.is_empty() && (layout.size.width <= 0.0 || layout.size.height <= 0.0) {
            continue;
        }
        let Some((style, content)) =
            crate::generated_content::markers::marker_render_info_with_compact_snapshots(
                document, cascade, owner, &snapshots,
            )
        else {
            continue;
        };
        if crate::paint_rules::hides_own_box(style) {
            continue;
        }
        if let Some((shaped, offset_x)) =
            document.shape_list_marker_text(&content, style, layout.padding.left)
        {
            let item_line = first_line(document, cascade, owner);
            let page = marker_page(
                item_line
                    .zip(marker_root_y.get(&owner).copied().flatten())
                    .map(|(line, root_y)| root_y + line.center),
                flow.as_ref(),
                first_pages.get(&owner).copied(),
            );
            let offset_y = marker_offset_y(item_line.as_ref(), &shaped, style);
            markers.insert(
                owner,
                MarkerText {
                    shaped: Arc::new(shaped),
                    offset_x,
                    offset_y,
                    color: style.color,
                    shadows: text_shadows(style),
                    page: page.map(|(index, _)| index),
                    page_origin: page.map(|(_, origin)| origin),
                    line_center: item_line.map(|line| line.center),
                },
            );
        }
    }
    Ok(markers)
}

/// How far the line of the shaped marker `shaped` moves down from its item's
/// border edge, given the item's first line `item_line`.
///
/// CSS Lists 3 §3.1: an outside marker sits on the baseline of its item's
/// first line. When the item lays out its own first line, the two baselines
/// are matched directly, which covers a marker or a first line with other
/// font metrics.
pub(crate) fn marker_offset_y(
    item_line: Option<&FirstLine>,
    shaped: &crate::StandaloneText,
    style: &ComputedValues,
) -> f32 {
    let marker_baseline = shaped
        .lines()
        .first()
        .map(|line| line.block_offset() + line.baseline(shodo::geometry::BaselineKind::Alphabetic));
    match (item_line.map(|line| line.baseline), marker_baseline) {
        (Some(item), Some(marker)) if (item - marker).is_finite() => item - marker,
        // Otherwise the marker is shaped with `line-height: normal`. An item
        // with another line height centres its first line's content area in
        // that height (CSS Inline 3 §5.1 half-leading), so the marker's line
        // moves by half the difference.
        _ => match style.line_height {
            raikiri_style::ComputedLineHeight::Normal => 0.0,
            _ => shaped.lines().first().map_or(0.0, |line| {
                (crate::layout::multicol::line_height_px(style) - line.block_size()) / 2.0
            }),
        },
    }
}

/// The page (its index and flow origin) that draws the marker of a list item,
/// given the flow position of the middle of the line the marker aligns with
/// and the page of the item's first fragment.
///
/// The marker belongs to the line it aligns with (CSS Lists 3 §3.1), so it goes
/// to the page holding that line's middle, which is a later page than the
/// item's first when pagination pushed the line down, as it does after a block
/// that fills the first page. An item without such a line, one placed more than
/// once, as in columns, and a flow that runs across the page (`flow` is `None`)
/// keep the marker on the item's first page.
pub(super) fn marker_page(
    flow_center: Option<f32>,
    flow: Option<&FlowPages<'_>>,
    first: Option<(u32, f32)>,
) -> Option<(u32, f32)> {
    let (Some(center), Some(flow), Some((first_page, _))) = (flow_center, flow, first) else {
        return first;
    };
    flow.around(center, center)
        .filter(|page| {
            page.page_index >= first_page
                && page.flow_range.is_some_and(|(start, end)| {
                    crate::layout::line_center_on_page(center, center, start, end)
                })
        })
        .min_by_key(|page| page.page_index)
        .map(|page| (page.page_index, page.content_origin_y))
        .or(first)
}

/// Identifies one line of a paragraph, independent of its paint coordinates.
///
/// Runs with different colors or fonts on the same line share this identity.
/// Coincident lines, including lines with zero line height, remain distinct.
/// The identity is scoped to the laid-out document and remains the same for
/// a repeated paragraph on different pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TextLineId {
    /// The paragraph's inline formatting context root, or a synthetic key
    /// for a standalone list marker. Synthetic keys are not DOM nodes.
    pub root: NodeId,
    /// Zero-based line index in that paragraph, before page slicing.
    pub index: usize,
}

/// One run of glyphs in one font and color, positioned on the page.
///
/// Positions are in CSS px with the origin at the top-left of the page box and
/// y growing downwards. Glyph `i` is drawn at
/// `origin + (advance[0] + … + advance[i - 1], 0) + (x_offset[i], y_offset[i])`,
/// where the sums run over [`Self::glyphs`] in order. Glyphs are listed left to
/// right, so a right-to-left run lists its last logical glyph first.
///
/// In a [`Self::vertical`] run, the pen moves down instead: glyph `i` is drawn
/// at `origin + (0, advance[0] + … + advance[i - 1]) + (x_offset[i], y_offset[i])`,
/// and glyphs are listed top to bottom. A glyph is drawn with its outline
/// origin at that point, turned by [`Self::glyph_transform`] when the run has
/// one.
///
/// The built-in painter moves the text with the boxes around it, by
/// relative offsets that layout leaves to paint and by `transform`. Inside
/// columns, positions include those moves, unlike [`crate::Fragment::rect`],
/// and a paragraph there under a transform that does more than translate
/// has no runs. Elsewhere, positions are where layout put the text, like
/// fragment rectangles, and [`Self::transform`] maps them to the page.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PositionedGlyphRun<'a> {
    /// The line containing this run, for painting decorations per line.
    pub line: TextLineId,
    /// What the text of the run comes from.
    pub source: RunSource,
    /// The font face.
    pub font: FontRef,
    /// Font size in CSS px.
    pub font_size: f32,
    /// Variation axis settings the run was shaped with.
    pub variations: Vec<FontVariation>,
    /// Normalized variation coordinates in the face's axis order, as
    /// F2Dot14 bits.
    pub normalized_coords: Vec<i16>,
    /// Synthetic bold and oblique applied to the face.
    pub synthesis: Synthesis,
    /// Pen position of the first glyph on the baseline. The baseline of a
    /// vertical run is a vertical line: the central baseline for upright
    /// text.
    pub origin: (f32, f32),
    // Keep the fragment edge relative to the movable first glyph origin.
    inline_offset: f32,
    /// Whether the run lies in a vertical line, so that its pen moves down
    /// the page rather than to the right.
    pub vertical: bool,
    /// Turns each glyph's outline about its origin: the outline's `x` and `y`
    /// map to `(a * x + c * y, b * x + d * y)`, with y growing downwards. Set
    /// for glyphs set sideways in vertical text, which are turned a quarter
    /// turn, and `None` for upright glyphs. Applied after
    /// [`Synthesis::skew`], and before [`Self::transform`].
    pub glyph_transform: Option<PaintTransform>,
    /// Inline size of the run.
    pub advance: f32,
    /// Ascent of the font at the run's size, above its alphabetic baseline.
    pub ascent: f32,
    /// Descent of the font at the run's size, as a positive distance below
    /// its alphabetic baseline.
    pub descent: f32,
    /// The run's part of the processed text: after white-space collapsing
    /// and text transformation, as it was shaped.
    pub text: &'a str,
    /// UTF-8 offset of [`Self::text`] in the processed text of its line.
    /// Within one line, runs and the images of generated content (see
    /// `Document::page_generated_image_text_position`) follow the logical (reading)
    /// order of these offsets, whatever their visual order.
    pub text_offset: usize,
    /// The glyphs, left to right.
    pub glyphs: Vec<Glyph>,
    /// Maps the run's positions, decorations and shadows to the page, where
    /// the built-in painter draws them. `None` when they are already on the
    /// page. In paint order, this is the product of the enclosing
    /// [`crate::PaintEvent::PushTransform`] events.
    pub transform: Option<PaintTransform>,
    /// Text color (used value).
    pub color: CssColor,
    /// Used decoration segments, including lines propagated from ancestors.
    /// Margin boxes carry their own lines. Generated body text, ellipses
    /// and vertical runs have no decoration segments
    /// in this version; the built-in painter draws no decoration lines on
    /// vertical text either.
    pub decorations: Vec<crate::DecorationLine>,
    /// Used `text-shadow` list of the run's text (CSS Text Decoration 3 §4),
    /// in declaration order: the first shadow is painted on top, and every
    /// shadow is painted below the run's glyphs and decorations. A shadow
    /// covers the glyphs and [`Self::decorations`] alike, moved by its
    /// offset and filled with its color. Empty for `none`.
    pub shadows: Vec<TextShadow>,
    /// Whether this page carries the run's text. A line that crosses the
    /// edge between two pages is listed on each page it reaches, and paints
    /// on each, but its text belongs to one of them: the page that holds
    /// its baseline, or its center when the baseline lies outside the line.
    /// Where this is `false`, paint the run without making its text
    /// extractable, so that the text is not found twice.
    pub owns_text: bool,
    /// The `::first-letter` box whose letters the run draws, by its
    /// generated node id, and the node those letters come from; `None` for
    /// other text.
    pub(crate) letter_box: Option<(usize, usize)>,
    // Borrow the original inputs until a consumer requests glyph reuse.
    table_glyph_inputs: Option<TableGlyphInputs<'a>>,
}

#[derive(Clone, Copy)]
struct TableGlyphInputs<'a> {
    style: &'a raikiri_style::ComputedValues,
    language: Option<&'a str>,
}

impl fmt::Debug for TableGlyphInputs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TableGlyphInputs")
            .field("language", &self.language)
            .finish_non_exhaustive()
    }
}

/// One used `text-shadow` of a [`PositionedGlyphRun`].
///
/// The shadow is the run's glyphs filled with [`Self::color`], moved by
/// [`Self::offset`] and blurred as for `box-shadow` (CSS Backgrounds 3 §7.1):
/// a Gaussian blur with a standard deviation of half the blur radius.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextShadow {
    /// Horizontal and vertical offset in CSS px, with y growing downwards.
    pub offset: (f32, f32),
    /// Blur radius in CSS px; zero draws a sharp shadow.
    pub blur_radius: f32,
    /// Shadow color, with `currentcolor` resolved to the text color.
    pub color: CssColor,
}

/// The used `text-shadow` list of text styled by `style`.
pub(crate) fn text_shadows(style: &ComputedValues) -> Vec<TextShadow> {
    style
        .text_shadow
        .iter()
        .map(|shadow| TextShadow {
            offset: (shadow.offset_x.px(), shadow.offset_y.px()),
            blur_radius: shadow.blur_radius.px().max(0.0),
            color: match shadow.color {
                TextShadowColor::Resolved(color) => color,
                _ => style.color,
            },
        })
        .collect()
}

impl PositionedGlyphRun<'_> {
    /// Left edge of the horizontal run or top edge of the vertical run,
    /// in CSS px before [`Self::transform`]. Add [`Self::advance`] for the
    /// opposite edge. These are the fragment boundaries for hit testing.
    /// The first glyph's [`Self::origin`] may be inset from this edge.
    pub fn inline_min(&self) -> f32 {
        let pen = if self.vertical {
            self.origin.1
        } else {
            self.origin.0
        };
        pen + self.inline_offset
    }

    pub(crate) fn table_glyph_style(&self) -> Option<crate::table_glyphs::TableGlyphStyle> {
        let inputs = self.table_glyph_inputs?;
        crate::table_glyphs::TableGlyphStyle::from_computed(inputs.style)?
            .with_language(inputs.language)
    }

    /// Whether this run belongs to a list marker painted separately from
    /// the item's inline content. Such markers use a separate line identity
    /// and are painted before the item's own overflow clip, while remaining
    /// inside its ancestor clips and opacity group.
    pub fn is_standalone_marker(&self) -> bool {
        matches!(self.source, RunSource::Generated(_, GeneratedKind::Marker))
            && generated_origin(self.line.root.0 as usize)
                .is_some_and(|(_, pseudo)| pseudo == PseudoElem::Marker)
    }
}

/// One glyph of a [`PositionedGlyphRun`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Glyph {
    /// Glyph id in the run's font.
    pub id: u32,
    /// Advance to the next glyph's pen position.
    pub advance: f32,
    /// Horizontal displacement from the pen position.
    pub x_offset: f32,
    /// Vertical displacement from the pen position, positive downwards.
    pub y_offset: f32,
    /// UTF-8 byte range of [`PositionedGlyphRun::text`] the glyph shows.
    /// Glyphs of one cluster share a range; a ligature covers every
    /// character it joins.
    pub text_range: Range<usize>,
}

/// What the text of a run comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunSource {
    /// A text node.
    Text(NodeId),
    /// The generated content of a pseudo-element, by its originating element.
    Generated(NodeId, GeneratedKind),
    /// The `text-overflow` ellipsis of a block container, by that container
    /// (CSS Overflow 3 §5.1). Its text is `…`, or periods when the font has
    /// no ellipsis character.
    Ellipsis(NodeId),
    /// The generated content of a page-margin box (CSS Paged Media 3 §4.2).
    MarginBox(raikiri_style::PageMarginBoxSlot),
}

/// The pseudo-element generated text or a generated box comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum GeneratedKind {
    /// `::before`.
    Before,
    /// `::after`.
    After,
    /// `::marker`.
    Marker,
    /// `::first-letter`. Only boxes carry it: the letter's text keeps the
    /// source of the text it comes from.
    FirstLetter,
}

/// A font face and its data.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FontRef {
    /// Identifies the face.
    pub id: FontId,
    /// The font file.
    pub data: FontBlob,
    /// Index of the face in a font collection file, 0 otherwise.
    pub index: u32,
}

/// Identifies a font face. Equal for runs in the same face of the same font
/// collection, and unchanged for as long as that collection is in use, so it
/// can key a painter's font cache together with the run's variations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId {
    blob: u64,
    index: u32,
}

impl FontId {
    pub(crate) fn from_blob_index(blob: u64, index: u32) -> Self {
        Self { blob, index }
    }
}

/// The bytes of a font file, shared without copying.
#[derive(Clone)]
pub struct FontBlob(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl FontBlob {
    /// The font file.
    pub fn as_bytes(&self) -> &[u8] {
        (*self.0).as_ref()
    }

    /// The shared font file, to hand to another library without copying.
    pub fn to_arc(&self) -> Arc<dyn AsRef<[u8]> + Send + Sync> {
        Arc::clone(&self.0)
    }
}

impl fmt::Debug for FontBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontBlob")
            .field("len", &self.as_bytes().len())
            .finish()
    }
}

/// An OpenType tag such as a variation axis name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tag(pub [u8; 4]);

/// One variation axis setting.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct FontVariation {
    /// Axis tag, such as `wght`.
    pub tag: Tag,
    /// Axis value in user units.
    pub value: f32,
}

/// Synthetic styling applied when the face lacks the requested weight or
/// style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Synthesis {
    /// Draw the outlines bolder.
    pub embolden: bool,
    /// Slant the outlines by this angle in degrees.
    pub skew: Option<f32>,
}

/// Why the runs of a paragraph are not reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextRunOmission {
    OverlappingColumnLines,
    UnrootedColumnFragments,
    Transform,
    SingularTransform,
    FragmentedTransform,
    ShiftedClip,
    FixedPlacement,
}

impl TextRunOmission {
    fn describe(self) -> &'static str {
        match self {
            Self::OverlappingColumnLines => {
                "the same paragraph line has overlapping column placements"
            }
            Self::UnrootedColumnFragments => "its column fragments have no rooted placement chain",
            Self::Transform => {
                "it or an ancestor inside columns has a transform that does more than translate"
            }
            Self::SingularTransform => {
                "it or an ancestor has a transform that cannot be inverted, so nothing of it is painted"
            }
            Self::FragmentedTransform => {
                "a box split into column fragments translates it by a percentage"
            }
            Self::ShiftedClip => {
                "inside columns, a relative offset or translation moves an overflow or column \
                 clip around it"
            }
            Self::FixedPlacement => {
                "it is inside a fixed box not placed by `top` and `left` lengths, \
                 or inside a box that is transformed, filtered or moved"
            }
        }
    }
}

/// Paragraphs whose original line identities do not uniquely select a column placement.
#[derive(Debug, Default, Clone)]
pub(super) struct RunContext {
    overlapping: HashSet<usize>,
    /// Elements laid out as column fragments, which the painter places from
    /// each fragment.
    pub(super) fragmented: HashSet<usize>,
    /// Elements a multicol container places in its columns, which the
    /// painter offsets by their relative inset. The container's own
    /// fragment and the fragments of boxes deeper inside a column child
    /// stand where block flow put the box, inset included.
    placed_in_column: HashSet<usize>,
    /// Elements with a column fragment the painter clips, with what it
    /// holds, where it draws that fragment.
    pub(super) fragment_clipped: HashSet<usize>,
    /// The body, whose layout can leave relative insets to paint.
    pub(super) body: Option<usize>,
    /// The HTML root whose CSS transform is applied around the canvas.
    canvas_root: Option<usize>,
    /// Whether the page areas differ between pages. Layout places fixed
    /// boxes against the first page area, while the painter places them
    /// from their `right` and `bottom` insets against each page's.
    page_areas_vary: bool,
}

enum Placements {
    Once(Option<usize>),
    Many(FxHashMap<Option<usize>, usize>),
}

fn root_placements(roots: &[ProjectedTextRoot]) -> FxHashMap<usize, Placements> {
    // Column fragments can repeat the same root many times. Reserve only
    // for placements outside columns, which usually have distinct roots.
    let count = roots.iter().filter(|r| r.fragmentainer.is_none()).count();
    let mut placements = FxHashMap::with_capacity_and_hasher(count, Default::default());
    for root in roots {
        placements
            .entry(root.node)
            .and_modify(|seen| {
                let columns = match seen {
                    Placements::Once(first) => {
                        let mut columns = FxHashMap::default();
                        columns.insert(*first, 1);
                        *columns.entry(root.fragmentainer).or_default() += 1;
                        *seen = Placements::Many(columns);
                        return;
                    }
                    Placements::Many(columns) => columns,
                };
                *columns.entry(root.fragmentainer).or_default() += 1;
            })
            .or_insert(Placements::Once(root.fragmentainer));
    }
    placements
}

impl RunContext {
    pub(super) fn new(
        document: &Document,
        roots: &[ProjectedTextRoot],
        pages: &[PageFragment],
    ) -> Self {
        let mut overlapping = HashSet::new();
        for (root, placements) in root_placements(roots) {
            let Placements::Many(columns) = placements else {
                continue;
            };
            let Some(node) = document.ifc_layout_node(root) else {
                overlapping.insert(generated_origin(root).map_or(root, |(owner, _)| owner));
                continue;
            };
            let Some(ranges) = node.ifc_multicol_fragments() else {
                overlapping.insert(root);
                continue;
            };
            if columns.contains_key(&None) || columns.values().any(|&count| count > 1) {
                overlapping.insert(root);
                continue;
            }
            let mut intervals: Vec<_> = ranges
                .iter()
                .filter(|range| columns.contains_key(&Some(range.fragmentainer)))
                .map(|range| (range.line_start, range.line_end))
                .collect();
            intervals.sort_unstable();
            if intervals.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                overlapping.insert(root);
            }
        }
        let body = crate::paint_rules::find_paint_root(document);
        let fragments = document.layout_fragments();
        let fragmented = fragments.iter().map(|fragment| fragment.node_id).collect();
        let placed_in_column = fragments
            .iter()
            .filter(|fragment| {
                fragment.parent.is_some_and(|parent| {
                    document
                        .get_node(fragments[parent].node_id)
                        .is_some_and(|owner| owner.is_multicol_container())
                })
            })
            .map(|fragment| fragment.node_id)
            .collect();
        let fragment_clipped = fragments
            .iter()
            .filter(|fragment| {
                fragment
                    .fragmentainer_clip
                    .is_some_and(|clip| clip.clips_content)
            })
            .map(|fragment| fragment.node_id)
            .collect();
        Self {
            overlapping,
            fragmented,
            placed_in_column,
            fragment_clipped,
            body,
            canvas_root: crate::layout::canvas_root_element(document),
            page_areas_vary: page_areas_vary(document, pages),
        }
    }
}

impl RunContext {
    /// How the painter moves box `id` for its own position and transform.
    pub(super) fn box_shift(
        &self,
        document: &Document,
        cascade: &CascadeResult,
        id: usize,
        cv: &ComputedValues,
    ) -> Result<BoxShift, TextRunOmission> {
        box_paint_shift(
            document,
            cascade,
            self,
            id,
            cv,
            self.fragmented.contains(&id),
            self.placed_in_column.contains(&id),
        )
    }
}

/// The block offset that layout applies to a box in normal flow for its
/// `position: relative` insets, resolved against the containing block as
/// layout resolves them. Layout places a sticky box without its offset.
fn layout_relative_offset_y(document: &Document, cascade: &CascadeResult, id: usize) -> f32 {
    if !matches!(document.nodes[id].position(), PositionValue::Relative) {
        return 0.0;
    }
    // Layout takes `top` over `-bottom` in every writing mode.
    crate::layout::layout_relative_insets(document, cascade, id, crate::layout::Precedence::LeftTop)
        .1
        .unwrap_or(0.0)
}

/// How the built-in painter moves one element and its subtree from their
/// layout location.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BoxShift {
    /// The relative offset that layout leaves to paint, plus the
    /// translation of a `transform` that only translates.
    pub(super) offset: (f32, f32),
    /// The element's `transform` does more than translate.
    pub(super) general: bool,
}

/// How far the built-in painter moves element `id` and its subtree from
/// their layout location: by a relative offset that layout leaves to paint,
/// and by its `transform`.
pub(super) fn box_paint_shift(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    id: usize,
    cv: &ComputedValues,
    fragmented: bool,
    placed_in_column: bool,
) -> Result<BoxShift, TextRunOmission> {
    let Some(node) = document.get_node(id) else {
        return Ok(BoxShift {
            offset: (0.0, 0.0),
            general: false,
        }); // cov:ignore: ancestors of a laid-out paragraph are arena nodes
    };
    // Layout already applies the relative offset of boxes in normal flow,
    // flex and grid, and of boxes on lines. The body, floats and table parts
    // and the boxes a multicol container places in its columns are placed
    // without it, and the painter adds it, as it adds the block offset that
    // manual column placement leaves out.
    let painted_inset = crate::layout::placed_without_relative_offset_for_layout(
        document,
        cascade,
        context.body,
        id,
    ) || (placed_in_column && !node.display().is_inline_level());
    let (mut dx, mut dy) = if painted_inset {
        crate::layout::used_relative_offset_for_layout(document, cascade, id)
    } else if node.needs_relative_block_paint_offset() {
        (
            0.0,
            crate::layout::used_relative_offset_for_layout(document, cascade, id).1,
        )
    } else {
        (0.0, 0.0)
    };
    if Some(id) == context.canvas_root
        || !crate::layout::is_transformable_for_layout(document, id, cv)
        || cv.transform.is_empty()
    {
        return Ok(BoxShift {
            offset: (dx, dy),
            general: false,
        });
    }
    if !super::paint_transform::translation_only(cv) {
        // The painter turns the box about its origin; see
        // `paint_transform::element_transform`.
        return Ok(BoxShift {
            offset: (dx, dy),
            general: true,
        });
    }
    // Percentages resolve against the reference box (CSS Transforms 1 §6).
    let insets = super::paint_transform::layout_reference_insets(cv, &node.layout);
    let size = raikiri_layout_geometry::Size {
        width: (node.layout.size.width - insets.left - insets.right).max(0.0),
        height: (node.layout.size.height - insets.top - insets.bottom).max(0.0),
    };
    // A fragment's percentages resolve against that fragment, which the
    // runs of a paragraph do not know.
    if fragmented
        && cv
            .transform
            .iter()
            .any(|function| function.translates_by_percent())
    {
        return Err(TextRunOmission::FragmentedTransform);
    }
    for function in cv.transform.iter() {
        let (x, y) = function
            .translation(f64::from(size.width), f64::from(size.height))
            .unwrap_or_default();
        dx += x as f32;
        dy += y as f32;
    }
    Ok(BoxShift {
        offset: (dx, dy),
        general: false,
    })
}

/// How many columns a multicol container lays its content out in; 1 for
/// any other box.
fn used_columns(document: &Document, id: usize) -> usize {
    let Some(node) = document.get_node(id) else {
        return 1; // cov:ignore: ancestors of a laid-out paragraph are arena nodes
    };
    let Some(style) = document.nodes.multicol_style(id) else {
        return 1;
    };
    let content_width = node.layout.content_box_width();
    crate::fragment::FragmentationContext::resolve(content_width, None, style)
        .map_or(1, |context| context.column_count)
}

/// Whether the page area of some page differs from the one layout placed
/// fixed boxes against.
fn page_areas_vary(document: &Document, pages: &[PageFragment]) -> bool {
    let (laid_out_width, laid_out_height) = document.fixed_page_area.unwrap_or_default();
    pages.iter().any(|page| {
        let (margins, insets) = (page.margins, page.content_insets);
        let width = page.page_box.width - margins.left - margins.right - insets.left - insets.right;
        let height =
            page.page_box.height - margins.top - margins.bottom - insets.top - insets.bottom;
        (width - laid_out_width).abs() > 1e-3 || (height - laid_out_height).abs() > 1e-3
    })
}

/// Whether the painter places `cv`'s box on each page differently than
/// layout does.
fn fixed_omission(
    cv: &ComputedValues,
    position: &PositionValue,
    page_areas_vary: bool,
    rtl: bool,
) -> Option<TextRunOmission> {
    // The painter places a fixed box on each page from its `left` length, or
    // its `right` length when `left` is auto, and likewise from `top` or
    // `bottom`, as layout does against the page area. It places a box from
    // other insets differently than layout, and one from `right` or
    // `bottom` against each page's area, which layout cannot follow when
    // the page areas differ. A right-to-left page area places a box with
    // both horizontal insets from `right`.
    let length = |inset: &ComputedLengthPercentageOrAuto| {
        matches!(inset, ComputedLengthPercentageOrAuto::Px(_))
    };
    let placed = |start: &ComputedLengthPercentageOrAuto,
                  end: &ComputedLengthPercentageOrAuto,
                  from_end: bool| {
        (length(start) && !from_end)
            || (!page_areas_vary
                && (from_end || matches!(start, ComputedLengthPercentageOrAuto::Auto))
                && length(end))
    };
    let horizontal_from_end = rtl && length(&cv.left) && length(&cv.right);
    (position == &PositionValue::Fixed
        && !(placed(&cv.left, &cv.right, horizontal_from_end)
            && placed(&cv.top, &cv.bottom, false)))
    .then_some(TextRunOmission::FixedPlacement)
}

/// Whether a column of element `id` clips its content: the element is a
/// multi-column container with more than one column, or a column fragment
/// the painter clips where it draws it.
pub(super) fn column_clip_owner(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    id: usize,
) -> bool {
    context.fragment_clipped.contains(&id) || columns_clip_owner(document, cascade, id)
}

/// Whether element `id` lays its contents out in more than one column,
/// each of which the painter clips.
fn columns_clip_owner(document: &Document, cascade: &CascadeResult, id: usize) -> bool {
    document
        .get_node(id)
        .is_some_and(|node| node.is_multicol_container())
        && cascade.computed.get(id).is_some_and(
            |cv| matches!(cv.column_count, ColumnCountValue::Count(count) if count > 1),
        )
        || used_columns(document, id) > 1
}

/// The boxes from the source of text root `root` up to the body, innermost
/// first, each with whether a box above it clips it to a column.
fn paint_chain(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    root: usize,
) -> Vec<(usize, bool)> {
    let root = generated_origin(root).map_or(root, |(owner, _)| owner);
    let mut chain = Vec::new();
    for id in document.inclusive_ancestors(document.ifc_source_owner(root)) {
        chain.push((id, false));
        // Preserve the body boundary of text-run placement and omission.
        // The canvas root is handled outside its inner motion policy.
        if Some(id) == context.body {
            break;
        }
    }
    let mut in_columns = false;
    for (id, below) in chain.iter_mut().rev() {
        *below = in_columns;
        in_columns |= column_clip_owner(document, cascade, context, *id);
    }
    chain
}

/// How far the built-in painter moves the lines of text root `root` from
/// their layout location inside columns, or what moves them that the runs
/// do not model.
///
/// Outside columns, the paint order lists the moves of the boxes around the
/// lines as transforms, and the runs carry them in
/// [`PositionedGlyphRun::transform`] (see [`run_transform`]). Inside
/// columns, the clips of the columns stay at their layout location, so the
/// offsets of the boxes there move the lines themselves.
pub(super) fn paint_shift(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    root: usize,
) -> Result<(f32, f32), TextRunOmission> {
    // The page area takes the direction of the root element.
    let rtl = context
        .body
        .and_then(|body| document.parent_of(body))
        .and_then(|html| cascade.computed.get(html))
        .is_some_and(|cv| cv.direction == Direction::Rtl);
    let (mut dx, mut dy) = (0.0, 0.0);
    // Whether a clip was among the boxes passed so far. The runs do not
    // model where the painter puts the clips inside columns, so an offset
    // of a box at or above such a clip omits them.
    let mut clipped = false;
    let mut fixed = false;
    for (id, in_columns) in paint_chain(document, cascade, context, root) {
        let Some(cv) = cascade.computed.get(id) else {
            continue; // cov:ignore: the cascade has a value for every arena node
        };
        if fixed {
            // spec: https://www.w3.org/TR/css-transforms-1/#containing-block-for-all-descendants
            // An ancestor that is the containing block of fixed boxes makes
            // the fixed box local to it, while the projection repeats it on
            // every page. Any other ancestor neither moves the fixed box in
            // layout, which places it against the page area, nor in the
            // painter, which places it from its insets.
            if crate::layout::establishes_fixed_containing_block_for_layout(document, id, cv) {
                return Err(TextRunOmission::FixedPlacement);
            }
            continue;
        }
        if let Some(reason) = fixed_omission(
            cv,
            document.nodes[id].position(),
            context.page_areas_vary,
            rtl,
        ) {
            return Err(reason);
        }
        let shift = context.box_shift(document, cascade, id, cv)?;
        if shift.general && super::paint_transform::is_singular(cv) {
            return Err(TextRunOmission::SingularTransform);
        }
        if in_columns {
            if shift.general {
                return Err(TextRunOmission::Transform);
            }
            // The one exception is the clip of a box's own column fragment:
            // the painter places it from where it paints that box, its own
            // offset included, so that offset moves the clip and the lines
            // together and the clip keeps the same lines.
            let own_fragment_clip = context.fragment_clipped.contains(&id);
            let other_clip = columns_clip_owner(document, cascade, id)
                || crate::paint_rules::element_has_overflow_clip(document, cascade, id);
            if (clipped || other_clip) && shift.offset != (0.0, 0.0) {
                return Err(TextRunOmission::ShiftedClip);
            }
            clipped |= own_fragment_clip || other_clip;
            dx += shift.offset.0;
            dy += shift.offset.1;
        }
        fixed = document.nodes[id].position() == &PositionValue::Fixed;
    }
    Ok((dx, dy))
}

/// How far the painter moves the boxes around text root `root` down the
/// page outside columns by offsets that only translate: the part of
/// [`run_transform`] that the built-in painter adds to a box's position
/// rather than to its transform.
pub(super) fn run_translation_y(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    root: usize,
) -> f32 {
    let mut dy = 0.0;
    for (id, in_columns) in paint_chain(document, cascade, context, root)
        .into_iter()
        .rev()
    {
        if in_columns {
            break;
        }
        let Some(cv) = cascade.computed.get(id) else {
            continue; // cov:ignore: the cascade has a value for every arena node
        };
        if document.nodes[id].position() == &PositionValue::Fixed {
            dy = 0.0;
        }
        if let Ok(shift) = context.box_shift(document, cascade, id, cv)
            && !shift.general
        {
            dy += shift.offset.1;
        }
    }
    dy
}

/// The transform from the coordinates the runs of text root `root` are
/// placed in on `page` to the page: the moves of the boxes around them
/// outside columns, outermost first, as the paint order lists them.
pub(super) fn run_transform(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    page: &PageFragment,
    root: usize,
) -> Option<PaintTransform> {
    let mut transform = PaintTransform::IDENTITY;
    let mut ancestors = (0.0, 0.0);
    for (id, in_columns) in paint_chain(document, cascade, context, root)
        .into_iter()
        .rev()
    {
        if in_columns {
            break;
        }
        let Some(cv) = cascade.computed.get(id) else {
            continue; // cov:ignore: the cascade has a value for every arena node
        };
        if document.nodes[id].position() == &PositionValue::Fixed {
            // The painter places a fixed box from its insets, whatever moves
            // its ancestors; one that an ancestor contains is omitted
            // first.
            transform = PaintTransform::IDENTITY;
            ancestors = (0.0, 0.0);
        }
        let Ok(shift) = context.box_shift(document, cascade, id, cv) else {
            continue; // cov:ignore: the runs of a box the painter cannot place are omitted first
        };
        if let Some(own) = super::paint_transform::element_transform(
            document,
            cascade,
            page,
            id,
            shift.offset,
            shift.general,
            ancestors,
        ) {
            transform = transform * own;
        }
        ancestors.0 += shift.offset.0;
        ancestors.1 += shift.offset.1;
    }
    (transform != PaintTransform::IDENTITY).then_some(transform)
}

/// How far the painter moves the runs of `root` from their layout
/// location, or why the runs cannot be positioned.
pub(super) fn placement(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    root: usize,
) -> Result<(f32, f32), TextRunOmission> {
    let root = generated_origin(root).map_or(root, |(owner, _)| owner);
    if document.ifc_layout_node(root).is_some() && context.overlapping.contains(&root) {
        return Err(TextRunOmission::OverlappingColumnLines);
    }
    paint_shift(document, cascade, context, root)
}

/// Why the runs of `root` cannot be positioned, if they cannot.
pub(super) fn omission(
    document: &Document,
    cascade: &CascadeResult,
    context: &RunContext,
    root: usize,
) -> Option<TextRunOmission> {
    placement(document, cascade, context, root).err()
}

/// `owner`'s first formatted line, from its border edge, where pagination
/// draws it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FirstLine {
    pub(crate) source: Option<(usize, usize)>,
    pub(super) baseline: f32,
    /// Whether the selected line metrics can align an image along physical Y.
    pub(super) horizontal: bool,
    /// The middle of the line box, which decides its page. A table row has
    /// no line box of its own, so its baseline stands in.
    pub(super) center: f32,
}

/// Finds `owner`'s first formatted line.
///
/// The first line may belong to the first in-flow block child, and so on
/// down (CSS Pseudo 4 §2.1.1); a block child with no line of its own is passed
/// over for the content after it, and an item with no line anywhere has none.
/// Floats, absolutely positioned boxes and the marker itself are
/// passed over, and a relative offset moves only the box it applies to. A
/// flex container orders its items itself, so its first line is the first
/// baseline its layout recorded; a grid container takes the line of an item
/// in its first row.
pub(crate) fn first_line(
    document: &Document,
    cascade: &CascadeResult,
    owner: usize,
) -> Option<FirstLine> {
    // `float` does not apply to flex items (CSS Flexbox 1 §3), so a flex
    // container's items are checked without it.
    let laid_out = |id: usize| {
        document.nodes.get(id).is_some_and(|node| {
            node.is_in_document()
                && node.kind() != NodeKind::Text
                && !node.is_display_none()
                && node.layout_position() != Position::Absolute
                && !generated_origin(id).is_some_and(|(_, pseudo)| pseudo == PseudoElem::Marker)
        })
    };
    let in_flow = |id: usize| {
        laid_out(id)
            && document
                .finished_style(cascade, id)
                .is_some_and(|style| style.view().float() == Float::None)
    };
    let node = document.nodes.get(owner)?;
    if matches!(
        node.display(),
        raikiri_style::property::DisplayValue::Table
            | raikiri_style::property::DisplayValue::InlineTable
    ) && !node.is_ifc_root()
    {
        return node.table_first_baseline.map(|baseline| FirstLine {
            source: None,
            baseline,
            center: baseline,
            horizontal: !node.used_writing_mode.is_vertical(),
        });
    }
    if node.formatting_context == FormattingContext::Grid {
        return grid_first_line(document, cascade, owner);
    }
    if node.formatting_context == FormattingContext::Flex {
        // A flex container orders its items itself, and its layout
        // records the first baseline they give it. The middle of that
        // line comes from the first item, in layout order, whose first
        // line has the baseline; when none matches, the baseline stands
        // in.
        let baseline = node.flex_first_baseline?;
        let (center, horizontal, source) = node
            .layout_children()
            .iter()
            .filter(|&&child| laid_out(child))
            .find_map(|&child| {
                let line = first_line(document, cascade, child)?;
                let top = document.nodes[child].layout.location.y
                    - layout_applied_relative_offset_y(document, cascade, child);
                ((top + line.baseline - baseline).abs() < 0.01).then_some((
                    top + line.center,
                    line.horizontal,
                    line.source,
                ))
            })
            .unwrap_or((baseline, false, None));
        return Some(FirstLine {
            source,
            baseline,
            center,
            horizontal: horizontal && !node.used_writing_mode.is_vertical(),
        });
    }
    let own_lines = node
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .filter(|lines| !lines.lines.is_empty());
    // The blocks that come before the first line of the item: the ones placed
    // before line zero when the item lays out lines of its own, else all its
    // block children.
    let blocks: Vec<usize> = match own_lines {
        Some(lines) => lines
            .block_line_starts
            .iter()
            .filter(|&&(child, line)| line == 0 && in_flow(child))
            .map(|&(child, _)| child)
            .collect(),
        None => block_children(document, owner, &in_flow),
    };
    // A block with no line of its own is passed over for the next content, as
    // it is when the first line box is looked for in the tree.
    for child in blocks {
        if let Some(line) = first_line(document, cascade, child) {
            // A relative offset moves the child, not the item's marker, so the
            // offset that layout already applied is taken back out.
            let y = document.nodes[child].layout.location.y
                - layout_applied_relative_offset_y(document, cascade, child);
            return Some(FirstLine {
                source: line.source,
                baseline: y + line.baseline,
                center: y + line.center,
                horizontal: line.horizontal,
            });
        }
    }
    // The lines start inside the border and padding, moved down by any
    // pagination shift.
    let lines = own_lines?;
    let layout = node.layout;
    let top = layout.border.top + layout.padding.top + lines.shift_of(0);
    lines.lines.first().map(|line| FirstLine {
        source: Some((owner, 0)),
        baseline: top
            + line.block_offset()
            + line.baseline(shodo::geometry::BaselineKind::Alphabetic),
        center: top
            + line.block_offset()
            + crate::layout::ifc::outside_marker::fit_height(line) / 2.0
            - crate::layout::ifc::outside_marker::fit_leading(document, owner, 0),
        horizontal: line.writing_mode() == WritingMode::HorizontalTb,
    })
}

/// A grid container's first line, from its border edge (CSS Grid 1 §11.5).
///
/// Among the items in the first row that holds any, in grid order (by
/// column, then in order-modified document order), the first one that takes
/// part in baseline alignment gives the line, or else the first one. An item
/// whose percentage height depends on the rows it spans takes no part (CSS
/// Grid 1 §6.4), as in layout. An
/// item with no line of its own gives the bottom of its border box (CSS Box
/// Alignment 3 §9.1). Text directly in the grid is an anonymous item of its
/// own.
fn grid_first_line(document: &Document, cascade: &CascadeResult, grid: usize) -> Option<FirstLine> {
    let node = document.nodes.get(grid)?;
    let container_style = document.finished_style(cascade, grid)?;
    let is_item = |id: usize| {
        document.nodes.get(id).is_some_and(|item| {
            item.is_in_document()
                && !item.is_display_none()
                && item.layout_position() != Position::Absolute
                && !generated_origin(id).is_some_and(|(_, pseudo)| pseudo == PseudoElem::Marker)
        })
    };
    let vertical = grid_baseline::runs_vertically(document, grid);
    let item = grid_baseline::first_baseline_item(node, is_item, |child| {
        document.finished_style(cascade, child).is_some_and(|item| {
            grid_baseline::aligns_by_baseline(&container_style.view(), &item.view(), vertical)
        })
    })?;
    // A relative offset moves the item's box, not the line the grid
    // takes its baseline from.
    let item_node = &document.nodes[item];
    let item_layout = item_node.layout;
    let top = item_layout.location.y - layout_applied_relative_offset_y(document, cascade, item);
    let bottom = item_layout.size.height;
    // Layout containment suppresses the item's own baseline, so one is
    // synthesized (CSS Contain 2 §3.2).
    let layout_contained = cascade.computed.get(item).is_some_and(|computed| {
        computed
            .contain
            .contains(raikiri_style::property::Contain::LAYOUT)
    });
    let line = if layout_contained {
        None
    } else {
        first_line(document, cascade, item)
    };
    Some(match line {
        Some(mut line) => {
            // A scroll container's baseline, and the line that decides its
            // page, stay within its border box (CSS Box Alignment 3 §9.1).
            let scrolls = document
                .finished_style(cascade, item)
                .is_some_and(|style| style.view().overflow().y.is_scroll_container());
            if scrolls {
                line.baseline = line.baseline.clamp(0.0, bottom);
                line.center = line.center.clamp(0.0, bottom);
            }
            FirstLine {
                source: line.source,
                baseline: top + line.baseline,
                center: top + line.center,
                horizontal: line.horizontal && !vertical,
            }
        }
        None => FirstLine {
            source: None,
            baseline: top + bottom,
            center: top + bottom,
            horizontal: false,
        },
    })
}

/// The vertical relative offset that layout already applied to `id`'s
/// location; the painter applies the others.
fn layout_applied_relative_offset_y(
    document: &Document,
    cascade: &CascadeResult,
    id: usize,
) -> f32 {
    if document.nodes[id].needs_relative_block_paint_offset() {
        0.0
    } else {
        layout_relative_offset_y(document, cascade, id)
    }
}

/// The in-flow block-level children of `id`, in order, when it has no line of
/// its own. Inline-level children generated no line there, so they are passed
/// over, and the children of a `display: contents` element count as its
/// parent's.
fn block_children(document: &Document, id: usize, in_flow: &impl Fn(usize) -> bool) -> Vec<usize> {
    let mut blocks = Vec::new();
    for &child in &document.nodes[id].children {
        if !in_flow(child) {
            continue;
        }
        match document.nodes[child].display() {
            raikiri_style::property::DisplayValue::Contents => {
                blocks.extend(block_children(document, child, in_flow));
            }
            display if display.is_inline_level() => {}
            _ => blocks.push(child),
        }
    }
    blocks
}

fn marker_runs<'a>(
    document: &'a Document,
    page: &PageFragment,
    root: &ProjectedTextRoot,
    owner: usize,
    shift: (f32, f32),
    out: &mut Vec<PositionedGlyphRun<'a>>,
) {
    let Some(marker) = document.page_projection.markers.get(&owner) else {
        return;
    };
    // A marker is drawn once, on the page holding the line it aligns with, or
    // on the item's first page when it aligns with none; it is never
    // duplicated on the item's other pages.
    if !root.is_repeat && marker.page != Some(page.page_index) {
        return;
    }
    let (dx, dy) = page.flow_shift(root.is_repeat);
    let x = page.content_box.x + root.x + shift.0 + marker.offset_x + dx;
    let top = page.content_box.y + root.y + shift.1 + dy;
    let y = marker.line_top(top, page.content_box.y + page.content_box.height);
    standalone_runs(
        &marker.shaped,
        (x, y),
        marker.color,
        &marker.shadows,
        NodeId::new(root.node as u64),
        RunSource::Generated(NodeId::new(owner as u64), GeneratedKind::Marker),
        out,
        None,
    );
}

impl crate::StandaloneText {
    /// Append the glyphs of a horizontal text cell at its content-box origin.
    /// Returns false for vertical lines, leaving the output untouched.
    pub fn append_cell_runs<'a>(
        &'a self,
        origin: (f32, f32),
        color: CssColor,
        cell: NodeId,
        text_node: NodeId,
        out: &mut Vec<PositionedGlyphRun<'a>>,
    ) -> bool {
        if self
            .lines()
            .iter()
            .any(|line| line.writing_mode().is_vertical())
        {
            return false;
        }
        standalone_runs(
            self,
            origin,
            color,
            &[],
            cell,
            RunSource::Text(text_node),
            out,
            None,
        );
        true
    }
}

/// Glyph runs of standalone text whose container's top-left is at `origin`,
/// in the way the built-in painter draws it.
///
/// With `starts`, also push the UTF-8 byte offset in the shaped text at
/// which each pushed run's [`PositionedGlyphRun::text`] begins.
#[allow(clippy::too_many_arguments)]
pub(crate) fn standalone_runs<'a>(
    text: &'a crate::StandaloneText,
    origin: (f32, f32),
    color: CssColor,
    shadows: &[TextShadow],
    line_root: NodeId,
    source: RunSource,
    out: &mut Vec<PositionedGlyphRun<'a>>,
    mut starts: Option<&mut Vec<usize>>,
) {
    let (x, y) = origin;
    for (index, line) in text.lines().iter().enumerate() {
        let converter = shodo::geometry::PhysicalConverter::new(
            line.writing_mode(),
            line.used_direction(),
            text.container(),
        );
        for fragment in line.fragments() {
            let shodo::Fragment::GlyphRun(run) = fragment else {
                continue;
            };
            let Some(font) = run.font_data() else {
                continue; // cov:ignore: plain marker glyph runs shaped with the document's font set always have a face
            };
            let font_index = font.index;
            let (bytes, blob) = font.data.into_raw_parts();
            let text_range = run.text_range();
            let shaped: Vec<_> = run.glyphs().collect();
            let clusters: Vec<_> = shaped.iter().map(|glyph| glyph.cluster).collect();
            let ranges = glyph_text_ranges(&clusters, text_range.start, text_range.end);
            let placed: Vec<_> = shaped
                .iter()
                .enumerate()
                .zip(ranges)
                .filter_map(|((i, glyph), range)| {
                    let (gx, gy) = run.glyph_origin(i)?;
                    let (gx, gy) =
                        converter.point(gx + text.hang_shift(index), gy + line.block_offset());
                    Some((x + gx, y + gy, glyph.id, glyph.advance, range))
                })
                .collect();
            let PlacedRun {
                origin,
                inline_offset,
                vertical,
                glyph_transform,
                glyphs,
            } = place_glyphs(
                &converter,
                (false, run.glyph_transform()),
                run.bidi_level() % 2 == 1,
                (x, y),
                [run.inline_start(), run.inline_start() + run.inline_size()].map(|inline| {
                    converter.point(
                        inline + text.hang_shift(index),
                        line.block_offset() + run.baseline(),
                    )
                }),
                placed,
            );
            let metrics = run.metrics();
            if let Some(starts) = starts.as_deref_mut() {
                // The text of the lines holds an object replacement character
                // for each image, which the content does not.
                starts.push(text.text_offset(text_range.start));
            }
            out.push(PositionedGlyphRun {
                line: TextLineId {
                    root: line_root,
                    index,
                },
                source,
                font: FontRef {
                    id: FontId {
                        blob,
                        index: font_index,
                    },
                    data: FontBlob(bytes),
                    index: font_index,
                },
                font_size: run.font_size(),
                variations: run.variations().iter().map(font_variation).collect(),
                normalized_coords: run
                    .normalized_coords()
                    .iter()
                    .map(|coord| coord.to_bits())
                    .collect(),
                synthesis: Synthesis {
                    embolden: run.embolden(),
                    skew: run.skew(),
                },
                origin,
                inline_offset,
                vertical,
                glyph_transform,
                advance: run.inline_size(),
                ascent: metrics.ascent,
                descent: metrics.descent,
                text_offset: text_range.start,
                text: line.text().get(text_range).unwrap_or_default(),
                glyphs,
                color,
                decorations: Vec::new(),
                shadows: shadows.to_vec(),
                transform: None,
                letter_box: None,
                owns_text: true,
                table_glyph_inputs: None,
            });
        }
    }
}

/// The raikiri-owned form of a shodo variation axis setting.
fn font_variation(variation: &shodo::style::FontVariation) -> FontVariation {
    FontVariation {
        tag: Tag(variation.tag),
        value: variation.value,
    }
}

/// The source of a run painted for `owner`, or `None` for an element that
/// supplied text of its own (such as the zero-width space of `<wbr>`).
fn run_source(document: &Document, owner: usize) -> Option<RunSource> {
    if let Some((element, pseudo)) = generated_origin(owner) {
        let kind = match pseudo {
            PseudoElem::After => GeneratedKind::After,
            PseudoElem::Marker => GeneratedKind::Marker,
            PseudoElem::Before | PseudoElem::FirstLine => GeneratedKind::Before,
            // Retained typographic boxes are projected with their original
            // text owner; unsupported box pseudos never supply text sources.
            _ => {
                return None;
            }
        };
        return Some(RunSource::Generated(NodeId::new(element as u64), kind));
    }
    (document.get_node(owner)?.kind() == NodeKind::Text)
        .then(|| RunSource::Text(NodeId::new(owner as u64)))
}

/// The text of an ellipsis run of `glyphs` glyphs, with each glyph's range.
/// The run holds no text of the line: it is one `…` glyph, or one period per
/// glyph when the font has no ellipsis character (`periods`, or a run of
/// more than one glyph).
fn ellipsis_text(glyphs: usize, periods: bool) -> (&'static str, Vec<Range<usize>>) {
    if glyphs == 1 && !periods {
        // The ellipsis character is three bytes long.
        return ("\u{2026}", std::iter::once(0..3).collect());
    }
    let count = glyphs.clamp(1, 3);
    let ranges = (0..glyphs).map(|index| {
        let index = index.min(count - 1);
        index..index + 1
    });
    (&"..."[..count], ranges.collect())
}

/// Byte ranges of `run_text` (the run's slice, starting at `run_start` in the
/// line's text) for glyphs with the given cluster starts, in logical order.
/// A cluster ends where the next cluster of the run starts.
fn glyph_text_ranges(clusters: &[u32], run_start: usize, run_end: usize) -> Vec<Range<usize>> {
    let mut starts: Vec<u32> = clusters.to_vec();
    starts.sort_unstable();
    starts.dedup();
    let len = run_end.saturating_sub(run_start);
    clusters
        .iter()
        .map(|&cluster| {
            let next = starts.partition_point(|&start| start <= cluster);
            let end = starts.get(next).map_or(run_end, |&start| start as usize);
            let start = (cluster as usize).saturating_sub(run_start).min(len);
            start..end.saturating_sub(run_start).clamp(start, len)
        })
        .collect()
}

/// A glyph at `(x, y)` on the page, with its id, advance and text range.
type PlacedGlyph = (f32, f32, u32, f32, Range<usize>);

// Ordered clusters can be placed as a group without a separate vector
// of cluster starts, a sorted copy, or a range for every glyph up front.
fn place_text(glyphs: &[LineGlyph], text: Range<usize>, (dx, dy): (f32, f32)) -> Vec<PlacedGlyph> {
    let place = |g: &LineGlyph, range| (dx + g.x, dy + g.y, g.id, g.advance, range);
    if !glyphs.is_sorted_by_key(|g| g.cluster) {
        let clusters: Vec<_> = glyphs.iter().map(|g| g.cluster).collect();
        let ranges = glyph_text_ranges(&clusters, text.start, text.end);
        return glyphs
            .iter()
            .zip(ranges)
            .map(|(g, range)| place(g, range))
            .collect();
    }
    let offset = |cluster: u32| (cluster as usize).clamp(text.start, text.end) - text.start;
    let mut placed = Vec::with_capacity(glyphs.len());
    let mut groups = glyphs.chunk_by(|a, b| a.cluster == b.cluster).peekable();
    while let Some(group) = groups.next() {
        let start = offset(group[0].cluster);
        let end = groups
            .peek()
            .map_or(text.len(), |next| offset(next[0].cluster));
        placed.extend(group.iter().map(|g| place(g, start..end)));
    }
    placed
}

/// Where a run is drawn: the fields of [`PositionedGlyphRun`] of the same
/// names.
struct PlacedRun {
    origin: (f32, f32),
    inline_offset: f32,
    vertical: bool,
    glyph_transform: Option<PaintTransform>,
    glyphs: Vec<Glyph>,
}

/// The origin, axis and glyph orientation of a run whose glyphs `placed` are
/// listed in logical order, with its glyphs listed in the order the pen
/// moves.
///
/// The pen runs along the physical axis of the run's inline axis: the line's,
/// or the paragraph's block axis for an annotation `turned` across it.
/// `axes` are the run's glyph axes in the line's logical coordinates, and
/// `baseline` holds the run's baseline endpoints relative to `line_origin`.
fn place_glyphs(
    converter: &shodo::geometry::PhysicalConverter,
    (turned, axes): (bool, shodo::GlyphTransform),
    rtl: bool,
    line_origin: (f32, f32),
    baseline: [(f32, f32); 2],
    mut placed: Vec<PlacedGlyph>,
) -> PlacedRun {
    let (inline_x, inline_y) = if turned {
        converter.vector(0.0, 1.0)
    } else {
        converter.vector(1.0, 0.0)
    };
    let vertical = inline_y.abs() > inline_x.abs();
    // Glyphs are listed in the direction the pen moves: left to right, or
    // top to bottom. A right-to-left run lists its last logical glyph first,
    // and so does a vertical run whose text runs upwards, as in
    // `sideways-lr`. An annotation is turned only beside horizontal text,
    // where its line runs down.
    let reverse = if vertical {
        placed
            .first()
            .zip(placed.last())
            .is_some_and(|(first, last)| last.1 < first.1)
    } else {
        rtl
    };
    if reverse {
        placed.reverse();
    }
    // The pen starts at the first glyph's position along the inline axis.
    let start = placed
        .first()
        .map_or((line_origin.0, line_origin.1), |first| (first.0, first.1));
    let [(baseline_x, baseline_y), (end_x, end_y)] = baseline;
    let inline_offset = if vertical {
        line_origin.1 + baseline_y.min(end_y) - start.1
    } else {
        line_origin.0 + baseline_x.min(end_x) - start.0
    };
    let origin = if vertical {
        (line_origin.0 + baseline_x, start.1)
    } else {
        (start.0, line_origin.1 + baseline_y)
    };
    let mut pen = origin;
    let glyphs = placed
        .into_iter()
        .map(|(x, y, id, advance, text_range)| {
            let glyph = Glyph {
                id,
                advance,
                x_offset: x - pen.0,
                y_offset: y - pen.1,
                text_range,
            };
            if vertical {
                pen.1 += advance;
            } else {
                pen.0 += advance;
            }
            glyph
        })
        .collect();
    let (a, b) = converter.vector(axes.inline_x, axes.block_x);
    let (c, d) = converter.vector(axes.inline_y, axes.block_y);
    let transform = PaintTransform::new(a, b, c, d, 0.0, 0.0);
    let glyph_transform = (transform != PaintTransform::IDENTITY).then_some(transform);
    PlacedRun {
        origin,
        inline_offset,
        vertical,
        glyph_transform,
        glyphs,
    }
}

/// Build the public run for one positioned run, with the line's origin on the
/// page at `(x, y)`.
fn glyph_run<'a>(
    document: &Document,
    line: &PositionedLine<'a>,
    positioned: &PositionedRun<'a>,
    (x, y): (f32, f32),
    line_id: TextLineId,
    single_run_line: bool,
    last_font: &mut Option<(shodo::font::FontId, FontRef)>,
) -> Option<PositionedGlyphRun<'a>> {
    let run = &positioned.run;
    let ellipsis = run.is_ellipsis();
    let source = if ellipsis {
        RunSource::Ellipsis(NodeId::new(positioned.owner as u64))
    } else {
        run_source(document, positioned.owner)?
    };
    let color = positioned.style.color;
    let font = if let Some((id, font)) = last_font
        && *id == run.font()
    {
        font.clone()
    } else {
        let font = run.font_data()?;
        let index = font.index;
        let (bytes, blob) = font.data.into_raw_parts();
        let font = FontRef {
            id: FontId { blob, index },
            data: FontBlob(bytes),
            index,
        };
        *last_font = Some((run.font(), font.clone()));
        font
    };
    let text_range = run.text_range();
    let glyphs = &positioned.glyphs;
    let (dx, dy) = (x + positioned.offset.0, y + positioned.offset.1);
    let (text, placed) = if ellipsis {
        // The periods of a fallback ellipsis are split into one run per font.
        let runs = line
            .line
            .fragments()
            .filter(|fragment| {
                matches!(fragment, shodo::Fragment::GlyphRun(other) if other.is_ellipsis())
            })
            .count();
        let (text, ranges) = ellipsis_text(glyphs.len(), runs > 1);
        let placed = glyphs
            .iter()
            .zip(ranges)
            .map(|(g, range)| (dx + g.x, dy + g.y, g.id, g.advance, range))
            .collect();
        (text, placed)
    } else {
        // An annotation's text is in its own line.
        let text_line = positioned
            .annotation
            .map_or(line.line, |annotation| annotation.line);
        (
            text_line.text().get(text_range.clone()).unwrap_or_default(),
            place_text(glyphs, text_range.clone(), (dx, dy)),
        )
    };
    // Both endpoints of the baseline, from the line origin. An annotation's
    // baseline lies in its own line, which may be turned across the
    // paragraph's.
    let baseline = [run.inline_start(), run.inline_start() + run.inline_size()].map(|inline| {
        positioned.annotation.map_or_else(
            || {
                line.converter
                    .point(inline, line.line.block_offset() + run.baseline())
            },
            |annotation| {
                let (inline, block) = annotation
                    .to_paragraph(inline, annotation.line.block_offset() + run.baseline());
                line.converter.point(inline, block)
            },
        )
    });
    let turned = positioned
        .annotation
        .is_some_and(|annotation| annotation.turned);
    let PlacedRun {
        origin,
        inline_offset,
        vertical,
        glyph_transform,
        glyphs,
    } = place_glyphs(
        &line.converter,
        (turned, positioned.glyph_transform()),
        run.bidi_level() % 2 == 1,
        (dx, dy),
        baseline,
        placed,
    );
    let metrics = run.metrics();
    Some(PositionedGlyphRun {
        line: line_id,
        source,
        font,
        font_size: run.font_size(),
        variations: run.variations().iter().map(font_variation).collect(),
        normalized_coords: run
            .normalized_coords()
            .iter()
            .map(|coord| coord.to_bits())
            .collect(),
        synthesis: Synthesis {
            embolden: run.embolden(),
            skew: run.skew(),
        },
        origin,
        inline_offset,
        vertical,
        glyph_transform,
        advance: run.inline_size(),
        ascent: metrics.ascent,
        descent: metrics.descent,
        text_offset: positioned
            .annotation
            .map_or(text_range.start, |annotation| annotation.text_offset),
        text,
        glyphs,
        color,
        decorations: Vec::new(),
        shadows: text_shadows(positioned.style),
        transform: None,
        owns_text: true,
        table_glyph_inputs: if single_run_line
            && text_range == (0..line.line.text().len())
            && matches!(source, RunSource::Text(_))
            && positioned.annotation.is_none()
            && line.line.writing_mode() == shodo::geometry::WritingMode::HorizontalTb
            && line.line.used_direction() == shodo::geometry::Direction::Ltr
            && run.bidi_level() == 0
        {
            Some(TableGlyphInputs {
                style: positioned.style,
                language: run.language(),
            })
        } else {
            None
        },
        letter_box: (positioned.style_owner != positioned.owner)
            .then_some((positioned.style_owner, positioned.owner)),
    })
}

/// Append the runs of `root` that belong to `page`.
fn root_runs<'a>(
    document: &'a Document,
    cascade: &'a CascadeResult,
    page: &PageFragment,
    selection: &super::text_index::PageLines,
    context: &RunContext,
    root: &ProjectedTextRoot,
    out: &mut Vec<PositionedGlyphRun<'a>>,
) -> Option<()> {
    // A paragraph that is not repeated needs its page's slice of the flow.
    let flow_range = if root.is_repeat {
        None
    } else {
        Some(page.flow_range?)
    };
    let shift = placement(document, cascade, context, root.node).ok()?;
    let transform = run_transform(document, cascade, context, page, root.node);
    let positioned = document
        .page_projection
        .text_index
        .view(document, cascade, root)?;
    // A repeated paragraph sits at the same place on every page; any other
    // is placed in its page's slice of the flow. The paint shift moves the
    // lines, not the page they belong to.
    let (dx, dy) = flow_range.map_or((0.0, 0.0), |(start, _)| page.flow_axis.page_shift(start));
    let x = page.content_box.x + root.x + shift.0 + dx;
    let y = page.content_box.y + root.y + shift.1 + dy;
    let decoration_context = crate::text_decoration::context_for_root(document, cascade, root.node);
    let mut last_font = None;
    for index in selection.indices(&positioned) {
        #[cfg(test)]
        super::work_tests::line_candidate();
        let Some(line) = positioned.line_at(index) else {
            continue;
        };
        let line_origin = (x + line.offset.0, y + line.offset.1);
        let owns_text =
            flow_range.is_none_or(|range| owns_line_text(document, page, range, root, &line));
        let decorations = crate::text_decoration::positioned_line_decorations(
            document,
            cascade,
            root.node,
            &decoration_context,
            &line,
            line_origin,
        );
        let single_run_line = positioned.all_lines().len() == 1
            && line.runs.len() == 1
            && line.line.fragments().nth(1).is_none();
        for (run, lines) in line.runs.iter().zip(decorations) {
            if let Some(mut run) = glyph_run(
                document,
                &line,
                run,
                line_origin,
                TextLineId {
                    root: NodeId::new(root.node as u64),
                    index: line.index,
                },
                single_run_line,
                &mut last_font,
            ) {
                // Decoration segments are horizontal lines; the lines of
                // vertical text are not described.
                if matches!(run.source, RunSource::Text(_)) && !run.vertical {
                    run.decorations = lines;
                }
                run.transform = transform;
                run.owns_text = owns_text;
                if let RunSource::Generated(owner, kind) = run.source
                    && let Some(own) =
                        pseudo_turn(document, cascade, page, root.node, owner, kind, line.index)
                {
                    run.transform = Some(transform.unwrap_or(PaintTransform::IDENTITY) * own);
                }
                out.push(run);
            } // cov:ignore: current positioned body runs have a source, style, font and nonempty glyphs; future element-owned runs may be omitted.
        }
    }
    Some(())
}

/// Whether `page`, whose slice of the flow is `range`, carries the text of
/// `line`, a line of `root` that the page lists. A line down the page that
/// crosses a page edge is listed on every page it reaches; its text goes
/// with its alphabetic baseline, as in a PDF that Chromium prints. The page
/// holding the baseline lists the line when the baseline lies inside the
/// line both where layout put it and where it is painted
/// ([`PageFragment::owns_line`]); otherwise the text goes with the line's
/// painted center, which its own page always lists. Lines across the page,
/// and the lines of a paragraph a page keeps whole, are listed on one page
/// only.
fn owns_line_text(
    document: &Document,
    page: &PageFragment,
    (start, end): (f32, f32),
    root: &ProjectedTextRoot,
    line: &PositionedLine<'_>,
) -> bool {
    if page.flow_axis != FlowAxis::Y || root.lines_along_x {
        return true;
    }
    let top = root.y + line.offset.1 + line.line.block_offset()
        - crate::layout::ifc::outside_marker::fit_leading(document, root.node, line.index);
    let bottom = top + crate::layout::ifc::outside_marker::fit_height(line.line);
    let (low, high) = page.flow_axis.line_extent(root, top, bottom);
    let baseline = root.y
        + root.painted_shift
        + line.offset.1
        + line.line.block_offset()
        + line
            .line
            .baseline(shodo::geometry::BaselineKind::Alphabetic);
    let inside = |top: f32, bottom: f32| baseline > top + 0.02 && baseline < bottom - 0.02;
    let point = if inside(low, high) && inside(top, bottom) {
        baseline
    } else {
        (low + high) * 0.5
    };
    crate::layout::line_center_on_page(point, point, start, end)
}

/// The transform of the atomic `::before` or `::after` of `owner` whose text
/// is on line `line` of paragraph `root` on `page`, about its box there (see
/// [`crate::paint_rules::pseudo_transform`]).
fn pseudo_turn(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageFragment,
    root: usize,
    owner: NodeId,
    kind: GeneratedKind,
    line: usize,
) -> Option<PaintTransform> {
    let owner = usize::try_from(owner.0).ok()?;
    let pseudo = match kind {
        GeneratedKind::Before => PseudoElem::Before,
        GeneratedKind::After => PseudoElem::After,
        _ => return None, // cov:ignore: generated runs come from `::before` and `::after`
    };
    let id = crate::generated_content::generated_node_id(owner, pseudo);
    let cv = crate::paint_rules::pseudo_transform(cascade, id)?;
    let piece = document
        .page_projection
        .generated_boxes
        .get(&page.page_index)?
        .get(&(root, owner, kind))?
        .iter()
        .find(|piece| piece.line == line)?;
    Some(super::paint_transform::box_transform(
        cv,
        piece.rect,
        piece.edges,
    ))
}

/// The id of the `::before` or `::after` that the generated node `node`
/// belongs to, or `None` for any other node.
fn before_or_after(node: usize) -> Option<usize> {
    match generated_origin(node)? {
        (owner, pseudo @ (PseudoElem::Before | PseudoElem::After)) => {
            Some(crate::generated_content::generated_node_id(owner, pseudo))
        }
        _ => None,
    }
}

/// The node whose table-header repeat moves the runs of text root `node`.
pub(super) fn text_source(document: &Document, node: usize) -> usize {
    generated_origin(node).map_or_else(|| document.ifc_source_owner(node), |(owner, _)| owner)
}

impl Document {
    /// The paragraphs with lines on one page, by the node that holds their
    /// lines (a generated id for generated content), in no particular
    /// order. Cheaper than [`Document::page_text_runs`] when only the
    /// owners matter.
    #[doc(hidden)]
    pub fn page_text_roots(&self, page_index: u32) -> impl Iterator<Item = usize> + '_ {
        let projection = &self.page_projection;
        projection
            .text_index
            .positions(page_index)
            .iter()
            .filter_map(|&position| projection.text_roots_by_page.get(position))
            .flatten()
            .map(|&index| projection.text_roots[index].node)
    }

    /// Positioned glyph runs of the paragraphs on one page, in document
    /// order. `cascade` is the one the document was laid out with.
    #[doc(hidden)]
    pub fn page_text_runs<'a>(
        &'a self,
        cascade: &'a CascadeResult,
        page_index: u32,
    ) -> Vec<PositionedGlyphRun<'a>> {
        let mut runs = Vec::new();
        let projection = &self.page_projection;
        let context = &projection.run_context;
        for &position in projection.text_index.positions(page_index) {
            let page = &projection.pages[position];
            let indices = projection.text_roots_by_page.get(position);
            for &index in indices.into_iter().flatten() {
                let mut root = projection.text_roots[index];
                let source = text_source(self, root.node);
                if let Some(shift) = self
                    .table_objects
                    .headers
                    .shift(source, page.content_origin_y)
                {
                    let Some(shift) = shift else {
                        continue;
                    };
                    root.y += shift - page.content_origin_y;
                    root.is_repeat = true;
                }
                if let Some((owner, PseudoElem::Marker)) = generated_origin(root.node) {
                    if let Ok(shift) = placement(self, cascade, context, root.node) {
                        let start = runs.len();
                        marker_runs(self, page, &root, owner, shift, &mut runs);
                        let transform = run_transform(self, cascade, context, page, root.node);
                        for run in &mut runs[start..] {
                            run.transform = transform;
                        }
                    }
                } else {
                    root_runs(
                        self,
                        cascade,
                        page,
                        projection
                            .text_index
                            .lines(position, index)
                            .expect("indexed paragraph has selected lines"),
                        context,
                        &root,
                        &mut runs,
                    );
                }
            }
        }
        runs
    }

    /// The ids of the `::before` and `::after` pseudo-elements whose content
    /// is on the lines of one page: their text, their images and their
    /// inline boxes. It reads the lines
    /// [`Document::page_text_runs`] places on the page without positioning
    /// their glyphs.
    pub(crate) fn page_generated_sources(
        &self,
        cascade: &CascadeResult,
        page_index: u32,
    ) -> HashSet<usize> {
        fn collect(line: &shodo::Line, out: &mut HashSet<usize>) {
            let boxes = line.fragments().filter_map(|fragment| match fragment {
                shodo::Fragment::Atomic(atomic) => Some(atomic.node.0 as usize),
                shodo::Fragment::InlineBox(inline) => Some(inline.node.0 as usize),
                _ => None,
            });
            let text = crate::layout::ifc::text_lines::glyph_owners(line);
            out.extend(boxes.chain(text).filter_map(before_or_after));
        }
        let mut sources = HashSet::new();
        let projection = &self.page_projection;
        for &position in projection.text_index.positions(page_index) {
            let page = &projection.pages[position];
            let indices = projection.text_roots_by_page.get(position);
            // A paragraph of a repeated table header that this page does not
            // show has no lines here, as in `page_text_runs`.
            let shown = |index: &&usize| {
                let source = text_source(self, projection.text_roots[**index].node);
                !matches!(
                    self.table_objects
                        .headers
                        .shift(source, page.content_origin_y),
                    Some(None)
                )
            };
            for &index in indices.into_iter().flatten().filter(shown) {
                let root = &projection.text_roots[index];
                let (Some(positioned), Some(selection)) = (
                    projection.text_index.view(self, cascade, root),
                    projection.text_index.lines(position, index),
                ) else {
                    continue;
                };
                for line in selection.indices(&positioned) {
                    if let Some(line) = positioned.line_at(line) {
                        collect(line.line, &mut sources);
                    }
                }
            }
        }
        sources
    }

    /// The paragraphs whose runs [`Document::page_text_runs`] leaves out, each
    /// with the reason.
    #[doc(hidden)]
    pub fn omitted_text_run_roots(&self, cascade: &CascadeResult) -> Vec<(NodeId, &'static str)> {
        let context = self.page_projection.run_context.clone();
        let mut seen = HashSet::new();
        let placed: HashSet<_> = self
            .page_projection
            .text_roots
            .iter()
            .map(|root| root.node)
            .collect();
        // A malformed nested fragment chain can make an entire paragraph
        // unreachable. Preserve its omission diagnostic without fabricating
        // a paint placement or publishing guessed glyph coordinates.
        let unrooted = self
            .layout_fragments()
            .iter()
            .filter(|fragment| {
                !placed.contains(&fragment.node_id)
                    && self
                        .get_node(fragment.node_id)
                        .is_some_and(|node| node.is_ifc_root())
            })
            .map(|fragment| {
                (
                    NodeId::new(self.ifc_source_owner(fragment.node_id) as u64),
                    TextRunOmission::UnrootedColumnFragments.describe(),
                )
            });
        self.page_projection
            .text_roots
            .iter()
            .filter_map(|root| {
                if let Some((owner, PseudoElem::Marker)) = generated_origin(root.node)
                    && !self.page_projection.markers.contains_key(&owner)
                {
                    return None;
                }
                let reason = omission(self, cascade, &context, root.node)?;
                Some((
                    NodeId::new(
                        generated_origin(root.node)
                            .map_or_else(|| self.ifc_source_owner(root.node), |(owner, _)| owner)
                            as u64,
                    ),
                    reason.describe(),
                ))
            })
            .chain(unrooted)
            .filter(|entry| seen.insert(*entry))
            .collect()
    }
}

#[cfg(test)]
mod tests;
