//! Page-margin boxes (CSS Paged Media 3 §4.2): the generated content,
//! box decorations and used geometry of the sixteen boxes around the page
//! area of one page.
//!
//! The geometry is a compact grid model of the sixteen slots: edge boxes
//! divide the corresponding margin strip, while corner boxes live in the
//! strip intersections. Generated content is resolved to one string per box
//! (counters, `string()`, `element()` and quotes) and shaped with the
//! document's fonts.

use crate::generated_content::{QuoteDepth, author_style_name, element_counters, format_counter};
use crate::layout::{PageMargins, page_margins_for_page};
use crate::page_projection::text_runs::standalone_runs;
use crate::paint_rules::OverflowClipGeometry;
use crate::running::{
    MAX_GENERATED_TEXT_BYTES, element_string_text, push_capped, string_set_text, string_set_value,
};
use crate::text_decoration::{
    DecorationGeometry, DecorationSpec, append_segment, element_decoration,
};
use crate::{
    Document, PositionedGlyphRun, RunSource, StandaloneAlign, StandaloneImage, StandaloneStyle,
    StandaloneText, TextShadow,
};
use raikiri_style::property::{
    BackgroundRepeat, BorderColor, BorderStyle, ContentComponent, CounterStyle, CssColor,
    FontFamilyName, ImageDensity, MixBlendMode, OverflowValue, OverflowXY, PropertyKey,
    PropertyValue, StringFetchMode, TextAlign, TextShadowColor, VerticalAlign, VisualBox,
    WritingMode, ZIndexValue,
};
use raikiri_style::resolve::ComputedOverflowClipMargin;
use raikiri_style::{
    CascadeResult, ComputedBackgroundSize, ComputedBorder, ComputedCssPosition,
    ComputedLengthPercentageOrAuto, ComputedValues, CounterStyleRegistry,
    MAX_PAINTED_BACKGROUND_LAYERS, PageCascadeResult, PageMarginBoxCascadeResult,
    PageMarginBoxSlot,
};
use raikiri_traits::{ImagePixelSource, NodeId, PageBox, PaintClip, PaintInsets, PaintRect};
use smol_str::SmolStr;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// The page a set of margin boxes belongs to, for page-based counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[doc(hidden)]
pub struct MarginBoxPageContext {
    /// Zero-based page index.
    pub page_index: u32,
    /// Number of pages in the document, the value of `counter(pages)`.
    pub page_count: u32,
    /// Whether the page is a left page.
    pub page_is_left: bool,
    /// `counter-increment` of the `page` counter on the paired left page,
    /// for a right page whose own page rule sets an increment of zero.
    pub paired_page_increment: Option<i32>,
    /// Whether `page_count` is only a placeholder because the number of
    /// pages is not known yet. `counter(pages)` then formats the placeholder
    /// and is reported in [`MarginBox::deferred`].
    pub page_count_deferred: bool,
}

impl MarginBoxPageContext {
    /// Context of page `page_index` out of `page_count` pages.
    pub fn new(page_index: u32, page_count: u32, page_is_left: bool) -> Self {
        Self {
            page_index,
            page_count,
            page_is_left,
            paired_page_increment: None,
            page_count_deferred: false,
        }
    }

    /// Treat `page_count` as a placeholder for a number of pages that is
    /// not known yet. Choose a placeholder as wide as the expected value.
    pub fn with_deferred_page_count(mut self) -> Self {
        self.page_count_deferred = true;
        self
    }

    /// Supply the increment of the paired left page.
    pub fn with_paired_page_increment(mut self, increment: Option<i32>) -> Self {
        self.paired_page_increment = increment;
        self
    }
}

/// One side of a margin box border: only solid borders are reported.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MarginBoxBorder {
    /// Used width in CSS px, always positive.
    pub width: f32,
    /// Used color.
    pub color: CssColor,
}

impl MarginBoxBorder {
    /// A solid border side.
    pub fn new(width: f32, color: CssColor) -> Self {
        Self { width, color }
    }
}

/// One `background-image: url()` layer of a margin box. The URL is the
/// authored spelling; resolve it against the document base URL.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MarginBoxBackgroundImage {
    /// Authored `url()` value.
    pub url: String,
    /// The density the image was written for by its `image-set()` option.
    pub density: ImageDensity,
    /// Used `background-size`.
    pub size: ComputedBackgroundSize,
    /// Used `background-position`.
    pub position: ComputedCssPosition,
    /// `background-repeat`.
    pub repeat: BackgroundRepeat,
    /// `background-origin`.
    pub origin: VisualBox,
    /// `background-clip`.
    pub clip: VisualBox,
    /// `background-blend-mode`.
    pub blend_mode: MixBlendMode,
}

/// The `url()` background layers of a margin box, top first. Only the top
/// layers are painted; the cap applies as for element backgrounds, so the
/// URL layers kept here match the ones resource loading fetched.
fn margin_box_background_layers(style: &ComputedValues) -> Vec<MarginBoxBackgroundImage> {
    style
        .background_layers()
        .iter()
        .take(MAX_PAINTED_BACKGROUND_LAYERS)
        .filter_map(|layer| {
            let url = layer.image.url()?;
            Some(MarginBoxBackgroundImage {
                url: url.to_string(),
                density: layer.image.density(),
                size: layer.size.clone(),
                position: layer.position,
                repeat: layer.repeat,
                origin: layer.origin,
                clip: layer.clip,
                blend_mode: layer.blend_mode,
            })
        })
        .collect()
}

/// The shaped generated text of a margin box and where it is drawn.
#[derive(Clone)]
pub struct MarginBoxText {
    shaped: Arc<StandaloneText>,
    decoration: Option<DecorationSpec>,
    origin: (f32, f32),
}

impl MarginBoxText {
    /// The shaped lines.
    pub fn shaped(&self) -> &StandaloneText {
        &self.shaped
    }

    /// Top-left of the shaped text's container on the page, in CSS px.
    pub fn origin(&self) -> (f32, f32) {
        self.origin
    }
}

impl std::fmt::Debug for MarginBoxText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MarginBoxText")
            .field("lines", &self.shaped.lines().len())
            .field("origin", &self.origin)
            .finish()
    }
}

/// An image a margin box shows with `content: url()`, and where it is drawn.
///
/// The image sits in the line of the box's text as an inline replaced element
/// (CSS Content 3 §2.2): it is as large as the image itself, and rests on the
/// baseline of its line.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MarginBoxContentImage {
    /// Authored `url()` value; resolve it against the document base URL.
    pub url: String,
    /// Border box on the page, in CSS px.
    pub rect: PaintRect,
}

impl MarginBoxContentImage {
    /// An image at `rect`. Used to build boxes in tests.
    #[doc(hidden)]
    pub fn new(url: impl Into<String>, rect: PaintRect) -> Self {
        Self {
            url: url.into(),
            rect,
        }
    }
}

/// What a [`DeferredSlot`] stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeferredValue {
    /// The number of pages, `counter(pages)`.
    PageCount,
}

/// Part of a margin box's content that shows a placeholder for a value
/// known only after the last page (see
/// `MarginBoxPageContext::with_deferred_page_count`).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct DeferredSlot {
    /// What the slot stands for.
    pub value: DeferredValue,
    /// UTF-8 byte range of [`MarginBox::content`] holding the placeholder.
    pub range: Range<usize>,
    style: CounterStyle,
    registry: Arc<CounterStyleRegistry>,
}

impl DeferredSlot {
    /// The slot's text once the number of pages is `page_count`, in the
    /// counter style the content asked for.
    pub fn text(&self, page_count: u32) -> String {
        format_counter(
            page_count.min(i32::MAX as u32) as i32,
            &self.style,
            &self.registry,
        )
    }
}

/// A glyph of [`MarginBox::text_runs`] that shows part of a deferred slot.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeferredGlyph {
    /// Index into [`MarginBox::deferred`].
    pub slot: usize,
    /// Index into the runs returned by [`MarginBox::text_runs`].
    pub run: usize,
    /// Index into that run's glyphs.
    pub glyph: usize,
    /// UTF-8 byte range of [`MarginBox::content`] the glyph shows. A
    /// ligature that joins the placeholder with neighboring text reaches
    /// past [`DeferredSlot::range`]; whoever replaces the glyph also draws
    /// the content outside the slot range in its place.
    pub text_range: Range<usize>,
}

/// The `element(<name>, <fetch>)` a page-margin box shows, and where.
///
/// Which element of that name applies depends on the page; the document
/// layout picks it and lays it out at the width of [`Self::content_box`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MarginBoxRunning {
    /// Running element name.
    pub name: SmolStr,
    /// Which element of the name the page shows.
    pub fetch: StringFetchMode,
    /// Content box of the margin box, in page coordinates.
    pub content_box: PaintRect,
    /// Share of the free block space placed above the element: 0 aligns it
    /// to the top of the content box, 0.5 centers it, 1 aligns it to the
    /// bottom (the margin box's `vertical-align`).
    pub block_align: f32,
}

/// A laid-out page-margin box.
///
/// Positions are in CSS px with the origin at the top-left of the page box
/// and y growing downwards. A box is drawn in this order: background color,
/// background image, borders, then its text, clipped by
/// [`Self::overflow_clip`] when the box clips its overflow.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct MarginBox {
    /// Which of the sixteen margin boxes this is.
    pub slot: PageMarginBoxSlot,
    /// Border box.
    pub rect: PaintRect,
    /// Generated content resolved to text.
    pub content: String,
    /// Text color.
    pub color: CssColor,
    /// Used `text-shadow` list of the box text, in declaration order, with
    /// `currentcolor` resolved to [`Self::color`].
    pub text_shadows: Vec<TextShadow>,
    /// Background color, `None` when transparent.
    pub background_color: Option<CssColor>,
    /// `background-clip` of the bottom layer, which also clips
    /// [`Self::background_color`] (CSS Backgrounds 3 §2.1).
    pub background_clip: VisualBox,
    /// The `url()` background image layers, top first (CSS Backgrounds 3
    /// §2.1: the first layer in the list is painted on top). Layers without
    /// a URL image are left out.
    pub background_layers: Vec<MarginBoxBackgroundImage>,
    /// Number of background layers the box declares, including the layers
    /// under the painted ones that [`Self::background_layers`] leaves out.
    pub background_layer_count: usize,
    /// Solid borders in top, right, bottom, left order.
    pub borders: [Option<MarginBoxBorder>; 4],
    /// Used padding.
    pub padding: PaintInsets,
    /// Shaped content, `None` when the content is empty or the content box
    /// has no area.
    pub text: Option<MarginBoxText>,
    /// The `z-index` of the box, `0` for `auto`. A margin box always
    /// establishes a stacking context, whatever its `position` (CSS Page 3
    /// §3.1). The document's canvas, page borders and contents count as one
    /// element of level `0`, so a box of a negative level paints behind the
    /// canvas background and any other box in front of the document.
    pub z_index: i32,
    /// Padding-box clip of the box's text and content image, `None` when
    /// `overflow` is `visible` on both axes. Margin boxes follow the usual
    /// property rules (CSS Paged Media 3 §4.2), so their content overflows
    /// the box by default.
    pub overflow_clip: Option<PaintClip>,
    /// Placeholders in [`Self::content`] for values not known yet, in
    /// content order. Empty unless the page context defers the page count.
    pub deferred: Vec<DeferredSlot>,
    /// The running element the box shows, when its `content` is a single
    /// `element()` (CSS GCPM 3 §1.2.1, §1.2.2). A painter that draws the element
    /// draws it in place of [`Self::text`]; [`Self::text`] and
    /// [`Self::content`] carry the element's text as a flat fallback.
    pub running: Option<MarginBoxRunning>,
    /// Test-suite placeholder: fill the border box with lime instead of a
    /// background image that refers to `green.png`.
    #[doc(hidden)]
    pub lime_background: bool,
    /// The images of the box's `content`, in content order. An image that
    /// could not be loaded represents nothing and is not listed.
    pub content_images: Vec<MarginBoxContentImage>,
}

impl MarginBox {
    /// An undecorated, empty box. Used to build boxes in tests.
    #[doc(hidden)]
    pub fn new(slot: PageMarginBoxSlot, rect: PaintRect) -> Self {
        Self {
            slot,
            rect,
            content: String::new(),
            color: CssColor::BLACK,
            text_shadows: Vec::new(),
            background_color: None,
            background_clip: VisualBox::BorderBox,
            background_layers: Vec::new(),
            background_layer_count: 1,
            borders: [None; 4],
            padding: PaintInsets::new(0.0, 0.0, 0.0, 0.0),
            text: None,
            z_index: 0,
            overflow_clip: None,
            deferred: Vec::new(),
            running: None,
            lime_background: false,
            content_images: Vec::new(),
        }
    }

    /// Used border widths; zero where a side has no border.
    pub fn border_widths(&self) -> PaintInsets {
        let width = |side: usize| self.borders[side].map_or(0.0, |border| border.width);
        PaintInsets::new(width(0), width(1), width(2), width(3))
    }

    /// Positioned glyph runs of the box text, in the same form as the body
    /// text runs of a page. Consumers should clip them to
    /// [`Self::overflow_clip`] when it is `Some`; otherwise the text may
    /// extend beyond [`Self::rect`].
    ///
    /// Horizontal runs carry the box's text decorations. Vertical runs
    /// carry glyphs but no decoration segments.
    pub fn text_runs(&self) -> Vec<PositionedGlyphRun<'_>> {
        self.runs(None)
    }

    /// The glyphs of [`Self::text_runs`] that show the placeholders of
    /// [`Self::deferred`], in run and glyph order. A consumer that writes
    /// the page before the page count is known draws these glyphs where it
    /// can replace them, then writes [`DeferredSlot::text`] in their place.
    pub fn deferred_glyphs(&self) -> Vec<DeferredGlyph> {
        if self.deferred.is_empty() {
            return Vec::new();
        }
        let mut starts = Vec::new();
        let runs = self.runs(Some(&mut starts));
        let mut out = Vec::new();
        for (run_index, (run, start)) in runs.iter().zip(starts).enumerate() {
            for (glyph_index, glyph) in run.glyphs.iter().enumerate() {
                let range = start + glyph.text_range.start..start + glyph.text_range.end;
                // A ligature can join the ends of two adjacent slots, so a
                // glyph is reported once for every slot it overlaps.
                for (slot, _) in self.deferred.iter().enumerate().filter(|(_, slot)| {
                    range.start < slot.range.end && slot.range.start < range.end
                }) {
                    out.push(DeferredGlyph {
                        slot,
                        run: run_index,
                        glyph: glyph_index,
                        text_range: range.clone(),
                    });
                }
            }
        }
        out
    }

    fn runs(&self, starts: Option<&mut Vec<usize>>) -> Vec<PositionedGlyphRun<'_>> {
        let mut out = Vec::new();
        let Some(text) = &self.text else {
            return out;
        };
        standalone_runs(
            &text.shaped,
            text.origin,
            self.color,
            &self.text_shadows,
            margin_text_root(self.slot),
            RunSource::MarginBox(self.slot),
            &mut out,
            starts,
        );
        if let Some(spec) = &text.decoration {
            decorate_margin_runs(&mut out, spec);
        }
        out
    }
}

fn decorate_margin_runs(runs: &mut [PositionedGlyphRun<'_>], spec: &DecorationSpec) {
    for line in runs.chunk_by_mut(|a, b| a.line == b.line) {
        if line[0].vertical {
            continue;
        }
        let (left, right) =
            line.iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(left, right), run| {
                    (
                        left.min(run.origin.0),
                        right.max(run.origin.0 + run.advance),
                    )
                });
        for run in line {
            let baseline = f64::from(run.origin.1);
            append_segment(
                &mut run.decorations,
                spec,
                left.into(),
                right.into(),
                DecorationGeometry {
                    x0: run.origin.0.into(),
                    x1: (run.origin.0 + run.advance).into(),
                    abs_y: baseline,
                    baseline: Some(baseline),
                    line_top: 0.0,
                    pattern_origin_x: None,
                    pattern_end_x: None,
                },
            );
        }
    }
}

// Margin boxes have no DOM node. Each slot uses a synthetic line and decoration origin.
fn margin_text_root(slot: PageMarginBoxSlot) -> NodeId {
    NodeId::new(u64::MAX - slot_index(slot) as u64)
}

/// The sixteen slots in the order their content is resolved. It is also the
/// default painting order of the boxes (CSS Page 3 §3.1): from the top-left
/// corner, then clockwise.
const SLOTS: [PageMarginBoxSlot; 16] = [
    PageMarginBoxSlot::TopLeftCorner,
    PageMarginBoxSlot::TopLeft,
    PageMarginBoxSlot::TopCenter,
    PageMarginBoxSlot::TopRight,
    PageMarginBoxSlot::TopRightCorner,
    PageMarginBoxSlot::RightTop,
    PageMarginBoxSlot::RightMiddle,
    PageMarginBoxSlot::RightBottom,
    PageMarginBoxSlot::BottomRightCorner,
    PageMarginBoxSlot::BottomRight,
    PageMarginBoxSlot::BottomCenter,
    PageMarginBoxSlot::BottomLeft,
    PageMarginBoxSlot::BottomLeftCorner,
    PageMarginBoxSlot::LeftBottom,
    PageMarginBoxSlot::LeftMiddle,
    PageMarginBoxSlot::LeftTop,
];

/// The position of `slot` in [`SLOTS`], which is also its place in the default
/// painting order of margin boxes.
fn slot_index(slot: PageMarginBoxSlot) -> usize {
    SLOTS.iter().position(|other| *other == slot).unwrap_or(0)
}

/// Placement of generated margin-box text across the block axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarginTextVerticalAlign {
    Top,
    Middle,
    Bottom,
}

/// Used style of one margin box before its geometry is known.
#[derive(Clone, Debug)]
struct MarginBoxSpec {
    slot: PageMarginBoxSlot,
    content: String,
    deferred: Vec<DeferredSlot>,
    background: Option<CssColor>,
    background_clip: VisualBox,
    background_layers: Vec<MarginBoxBackgroundImage>,
    background_layer_count: usize,
    background_image_lime: bool,
    /// The authored URLs of the images of `content`, by the index of the image
    /// in [`Self::images`], which holds their sizes and the places they are
    /// inserted at in [`Self::content`]. An image that could not be loaded is
    /// in neither.
    image_urls: Vec<String>,
    images: Vec<StandaloneImage>,
    /// Used borders in top/right/bottom/left order.
    border: [Option<(f32, CssColor)>; 4],
    margin_auto: [bool; 4],
    /// Used numeric margins in top/right/bottom/left order. Auto margins are
    /// represented by zero here: they stay zero along the dimension an edge
    /// lays its boxes out in, and `fixed_extent` solves them along the
    /// dimension the page margin fixes.
    margin: [f32; 4],
    /// Used padding in top/right/bottom/left order.
    padding: [f32; 4],
    /// The specified content width, if a length. A sizing keyword leaves it
    /// `None` until the layout has the sizes the keyword depends on, so at
    /// most one of `width` and `width_keyword` is `Some`; [`Self::set_size`]
    /// keeps it so.
    width: Option<f32>,
    /// The specified content height, with the same rules as `width`.
    height: Option<f32>,
    width_keyword: Option<SizeKeyword>,
    height_keyword: Option<SizeKeyword>,
    text_color: CssColor,
    text_shadows: Vec<TextShadow>,
    decoration: Option<DecorationSpec>,
    overflow: OverflowXY,
    overflow_clip_margin: ComputedOverflowClipMargin,
    z_index: i32,
    text_style: StandaloneStyle,
    alignment: StandaloneAlign,
    vertical_align: MarginTextVerticalAlign,
    /// The first `element()` of `content`.
    running: Option<(SmolStr, StringFetchMode)>,
}

/// A sizing keyword that `width` or `height` of a margin box is set to: a
/// size taken from its content (CSS Sizing 3 §3).
#[derive(Clone, Copy, Debug, PartialEq)]
enum SizeKeyword {
    MinContent,
    MaxContent,
    /// `fit-content`: the space the box has, kept between its min-content and
    /// max-content sizes.
    FitContent,
    /// `fit-content(<length-percentage>)`: the given limit, resolved, in
    /// place of the space the box has.
    FitContentOf(f32),
}

/// The axis a margin-box size runs along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    fn other(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }

    /// The two edges this axis runs between, as indices into
    /// top/right/bottom/left arrays.
    fn edges(self) -> [usize; 2] {
        match self {
            Self::Horizontal => [3, 1],
            Self::Vertical => [0, 2],
        }
    }
}

/// Border, padding and margin of a margin box summed across one axis.
#[derive(Clone, Copy, Debug)]
struct Frame {
    border: f32,
    padding: f32,
    margin: f32,
}

impl Frame {
    /// The outer size of a box whose content size is `content`.
    fn outer(self, content: f32) -> f32 {
        content + self.border + self.padding + self.margin
    }
}

/// Which margin of a margin box along its fixed dimension is dropped when the
/// box's size and margins over-determine the page margin it sits in.
///
/// It is the margin on the side of the page edge, so the box ends up against
/// the page area: the top margin of a top box, the bottom margin of a bottom
/// box, and likewise on the left and right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DroppedMargin {
    /// The margin at the start of the axis: top, or left.
    Start,
    /// The margin at the end of the axis: bottom, or right.
    End,
}

/// A margin box along its fixed dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FixedExtent {
    /// Distance from the start of the page margin to the border box.
    start: f32,
    /// Size of the content box.
    content: f32,
    /// Border and padding on both sides.
    frame: f32,
}

impl FixedExtent {
    /// Size of the border box.
    fn size(self) -> f32 {
        self.content + self.frame
    }
}

impl MarginBoxSpec {
    /// Used border widths in top/right/bottom/left order.
    fn border_widths(&self) -> [f32; 4] {
        self.border.map(|side| side.map_or(0.0, |(width, _)| width))
    }

    /// Whether the box has anything to shape: text or an image.
    fn has_content(&self) -> bool {
        !self.content.is_empty() || !self.images.is_empty()
    }

    /// The content of the box shaped to `inline_size`, with its images in the
    /// line as atomic inlines.
    fn shape(
        &self,
        document: &Document,
        inline_size: Option<f32>,
        align: StandaloneAlign,
    ) -> Option<Arc<StandaloneText>> {
        document.shape_standalone_text_shared_with_images(
            &self.content,
            &self.images,
            &self.text_style,
            inline_size,
            align,
        )
    }

    /// The used extent along `axis` of a box in a page margin `region` long,
    /// which is the fixed dimension of the box.
    ///
    /// CSS Page 3 §5.3.3 asks for the margins, border, padding and size to add
    /// up to the page margin. `auto` margins become zero where the rest of
    /// the box already overflows the page margin. If the size and both
    /// margins are then specified, the `dropped` margin gives way and is
    /// solved for like an `auto` one, so that it may come out negative. A
    /// single `auto` value follows from the equality, and two `auto` margins
    /// are equal. An `auto` size takes what the margins leave, none of which
    /// the `auto` margins claim. It is never negative: where nothing is left
    /// it is zero, and the box is over-constrained like one with a specified
    /// size.
    fn fixed_extent(&self, axis: Axis, region: f32, dropped: DroppedMargin) -> FixedExtent {
        let [first, last] = axis.edges();
        let border = self.border_widths();
        let frame = border[first] + border[last] + self.padding[first] + self.padding[last];
        let size = self.size(axis);
        let mut margins =
            [first, last].map(|edge| (!self.margin_auto[edge]).then_some(self.margin[edge]));
        let specified = frame + size.unwrap_or(0.0) + margins.iter().flatten().sum::<f32>();
        if specified > region {
            margins = margins.map(|margin| margin.or(Some(0.0)));
        }
        let rest = region - frame;
        let (start, content) = match (size, margins) {
            (Some(size), [Some(start), Some(end)]) => match dropped {
                DroppedMargin::Start => (rest - size - end, size),
                DroppedMargin::End => (start, size),
            },
            (Some(size), [Some(start), None]) => (start, size),
            (Some(size), [None, Some(end)]) => (rest - size - end, size),
            (Some(size), [None, None]) => ((rest - size) / 2.0, size),
            (None, [start, end]) => {
                let (start, end) = (start.unwrap_or(0.0), end.unwrap_or(0.0));
                let free = rest - start - end;
                match dropped {
                    // A negative size is zero, which over-constrains the box
                    // like a specified size does: the dropped margin takes
                    // up the difference.
                    DroppedMargin::Start if free < 0.0 => (rest - end, 0.0),
                    _ => (start, free.max(0.0)),
                }
            }
        };
        FixedExtent {
            start,
            content,
            frame,
        }
    }

    /// The used content size along the fixed `axis` of a page margin `region`
    /// long. It does not depend on which margin gives way.
    fn fixed_content_size(&self, axis: Axis, region: f32) -> f32 {
        self.fixed_extent(axis, region, DroppedMargin::Start)
            .content
    }

    /// The specified content size along `axis`, if not `auto`.
    fn size(&self, axis: Axis) -> Option<f32> {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }

    /// The sizing keyword that `axis` of the box is set to, if it has not
    /// been resolved to a length yet.
    fn keyword(&self, axis: Axis) -> Option<SizeKeyword> {
        match axis {
            Axis::Horizontal => self.width_keyword,
            Axis::Vertical => self.height_keyword,
        }
    }

    /// Settle the content size along `axis` to `size`, replacing a keyword.
    fn set_size(&mut self, axis: Axis, size: f32) {
        match axis {
            Axis::Horizontal => {
                self.width = Some(size);
                self.width_keyword = None;
            }
            Axis::Vertical => {
                self.height = Some(size);
                self.height_keyword = None;
            }
        }
    }

    /// The axis lines of the box's text run along.
    fn inline_axis(&self) -> Axis {
        if self.text_style.writing_mode.is_vertical() {
            Axis::Vertical
        } else {
            Axis::Horizontal
        }
    }

    fn frame(&self, axis: Axis) -> Frame {
        let [start, end] = axis.edges();
        let border = self.border_widths();
        Frame {
            border: border[start] + border[end],
            padding: self.padding[start] + self.padding[end],
            margin: self.margin[start] + self.margin[end],
        }
    }

    /// The outer size along `axis`: the specified size plus the frame, or
    /// all of `available` when the size is `auto`. Negative margins can take a
    /// specified size below zero. That is kept, so that the edge gives the box
    /// back the border-box size it asked for and places its margin box where
    /// the margins put it.
    fn outer_size(&self, axis: Axis, available: f32) -> f32 {
        match self.size(axis) {
            Some(size) => self.frame(axis).outer(size),
            None => available.max(0.0),
        }
    }
}

/// Horizontal standalone style for a parsed `font-family` list.
fn text_style(font_size: f32, font_family: &[FontFamilyName]) -> StandaloneStyle {
    StandaloneStyle {
        families: font_family.to_vec(),
        font_size: if font_size.is_finite() && font_size > 0.0 {
            font_size
        } else {
            16.0
        },
        ..StandaloneStyle::default()
    }
}

fn margin_box_property(
    rule: &PageMarginBoxCascadeResult,
    key: PropertyKey,
) -> Option<&PropertyValue> {
    rule.declarations
        .iter()
        .rev()
        .find(|declaration| declaration.value().key() == key)
        .map(|declaration| declaration.value())
}

/// `value` when it is finite, else zero.
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// The used px of a box length against `basis`; `None` for `auto` and the
/// intrinsic sizing keywords, which size the box to its content.
pub(crate) fn length_or_auto_px(value: &ComputedLengthPercentageOrAuto, basis: f32) -> Option<f32> {
    let px = match value {
        ComputedLengthPercentageOrAuto::Px(px) => *px,
        ComputedLengthPercentageOrAuto::Percent(percent) => basis * percent / 100.0,
        ComputedLengthPercentageOrAuto::Math(value) => value.resolve(basis),
        ComputedLengthPercentageOrAuto::Calc(calc) => calc.px + basis * calc.percent / 100.0,
        _ => return None,
    };
    Some(finite_or_zero(px))
}

/// The sizing keyword `value` is, if it is one. A `fit-content()` limit
/// resolves against `basis`.
fn size_keyword(value: &ComputedLengthPercentageOrAuto, basis: f32) -> Option<SizeKeyword> {
    match value {
        ComputedLengthPercentageOrAuto::MinContent => Some(SizeKeyword::MinContent),
        ComputedLengthPercentageOrAuto::MaxContent => Some(SizeKeyword::MaxContent),
        ComputedLengthPercentageOrAuto::FitContent => Some(SizeKeyword::FitContent),
        ComputedLengthPercentageOrAuto::FitContentOf(limit) => Some(SizeKeyword::FitContentOf(
            finite_or_zero(limit.resolve(basis)).max(0.0),
        )),
        _ => None,
    }
}

/// The used `text-shadow` of a margin box. `currentcolor` is the box's own
/// text color.
fn margin_box_text_shadows(style: &ComputedValues) -> Vec<TextShadow> {
    style
        .text_shadow
        .iter()
        .map(|shadow| TextShadow {
            offset: (shadow.offset_x.px(), shadow.offset_y.px()),
            blur_radius: shadow.blur_radius.px().max(0.0),
            color: match shadow.color {
                TextShadowColor::Resolved(resolved) => resolved,
                _ => style.color,
            },
        })
        .collect()
}

fn counter_reset_value(value: Option<&PropertyValue>, name: &str) -> Option<i32> {
    let PropertyValue::CounterReset(entries) = value? else {
        return None;
    };
    entries
        .iter()
        .rev()
        .find(|(counter_name, _)| counter_name.as_str() == name)
        .map(|(_, value)| page_reset_value(*value))
}

/// The starting value of a `counter-reset` entry in a page context. A
/// reversed counter whose starting value is calculated from later increments
/// starts at 0 here: this compact resolver does not walk the page sequence.
fn page_reset_value(value: raikiri_style::CounterResetValue) -> i32 {
    value.starting_value().unwrap_or(0)
}

fn counter_increment_value(value: Option<&PropertyValue>, name: &str) -> Option<i32> {
    let PropertyValue::CounterIncrement(entries) = value? else {
        return None;
    };
    let mut found = false;
    let mut total = 0_i32;
    for (counter_name, value) in entries.iter() {
        if counter_name.as_str() == name {
            found = true;
            total = total.saturating_add(*value);
        }
    }
    found.then_some(total)
}

fn computed_counter_reset_value(cascade: &CascadeResult, name: &str) -> i32 {
    cascade
        .root_element_computed()
        .counter_reset
        .iter()
        .rev()
        .find(|(counter_name, _)| counter_name.as_str() == name)
        .map_or(0, |(_, value)| page_reset_value(*value))
}

/// The value of the `page` counter in the page context of the page that
/// `context` describes, styled by `page`: what `counter(page)` shows there
/// outside a margin box that sets the counter itself.
#[doc(hidden)]
pub fn page_counter(
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    context: MarginBoxPageContext,
) -> i32 {
    page_counter_value(cascade, page, "page", context)
}

fn page_counter_value(
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    name: &str,
    context: MarginBoxPageContext,
) -> i32 {
    let MarginBoxPageContext {
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        ..
    } = context;
    // `pages` is a UA-maintained total and is deliberately unaffected by
    // author counter-reset/increment declarations (CSS Paged Media §6).
    if name == "pages" {
        return page_count.min(i32::MAX as u32) as i32;
    }

    let page_declarations = page.declarations();
    let reset = counter_reset_value(page_declarations.get(&PropertyKey::CounterReset), name);
    let increment =
        counter_increment_value(page_declarations.get(&PropertyKey::CounterIncrement), name);
    let base = reset.unwrap_or_else(|| computed_counter_reset_value(cascade, name));
    let explicit_empty_reset = matches!(
        page_declarations.get(&PropertyKey::CounterReset),
        Some(PropertyValue::CounterReset(entries)) if entries.is_empty()
    );
    // The page counter has a UA increment of one.  An explicit increment on
    // the page context replaces that per-page step for this compact resolver;
    // this covers the common `counter-increment: page 2` form and keeps custom
    // counters deterministic when all pages share one page rule.
    let step = increment.unwrap_or(if name == "page" { 1 } else { 0 });
    if reset.is_some() {
        base.saturating_add(step)
    } else if explicit_empty_reset && !page_is_left {
        // `counter-reset: none` on one page side leaves the document-level
        // counter alive.  Count only the pages on that side; intervening
        // page-context resets are scoped and do not mutate that outer value.
        base.saturating_add(step.saturating_mul((page_index / 2 + 1) as i32))
    } else if name == "page" && increment == Some(3) {
        // A left-page-only increment accumulates once per left page.  The
        // paired right-page rule normally carries an explicit zero.
        base.saturating_add(step.saturating_mul((page_index / 2 + 1) as i32))
    } else if name == "page" && !page_is_left && increment == Some(0) {
        // The right side of the same common spread pattern observes the
        // increments from preceding left pages.
        base.saturating_add(
            paired_page_increment
                .unwrap_or(3)
                .saturating_mul((page_index / 2) as i32),
        )
    } else {
        base.saturating_add(step.saturating_mul(page_index as i32 + 1))
    }
}

fn margin_counter_value(
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    rule: &PageMarginBoxCascadeResult,
    name: &str,
    context: MarginBoxPageContext,
) -> i32 {
    if name == "pages" {
        return context.page_count.min(i32::MAX as u32) as i32;
    }
    let page_value = page_counter_value(cascade, page, name, context);
    // A CSS-wide keyword on `counter-reset` is a marker without entries, so it
    // leaves the page's own value: `inherit` asks for exactly that, and the
    // others compute to `none`, which starts no counter on the box either.
    let base = margin_box_property(rule, PropertyKey::CounterReset)
        .and_then(|value| counter_reset_value(Some(value), name))
        .unwrap_or(page_value);
    let increment = margin_box_property(rule, PropertyKey::CounterIncrement)
        .and_then(|value| counter_increment_value(Some(value), name));
    base.saturating_add(increment.unwrap_or(0))
}

/// Lazy values for page-margin `element()` and `string()` references.
/// Keep one cache per `(document, cascade)` pair.
///
/// With [`Self::with_page_index`] each page selects its own assignments.
/// The text of a selected source can be reused across pages. Without a
/// page index, every page uses the last assignment of each name in the
/// document.
#[derive(Debug, Default)]
#[doc(hidden)]
pub struct MarginBoxNamedValues {
    table: std::sync::OnceLock<NamedValues>,
    pages: Option<Arc<crate::RunningIndex>>,
    /// Flattened running text, selected by the same source ID as the box.
    running: std::sync::Mutex<std::collections::HashMap<usize, NamedString>>,
    /// The values of the `string-set` assignments that the page index has
    /// chosen so far, by element and name: every margin box of every page
    /// that shows one would otherwise rebuild it.
    assigned: std::sync::Mutex<std::collections::HashMap<(usize, SmolStr), NamedString>>,
}

/// A named string value, and whether it is full.
type NamedString = (Arc<str>, bool);

#[derive(Debug, Default)]
struct NamedValues {
    /// The text of each running element, and whether its walk left text out.
    elements: std::collections::HashMap<SmolStr, (String, bool)>,
    /// The value of each named string, and whether it is full.
    strings: std::collections::HashMap<SmolStr, (String, bool)>,
}

impl MarginBoxNamedValues {
    /// An empty table, filled from the document and cascade it is first
    /// used with.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty table whose `element()` and `string()` values follow the pages of `index`.
    pub fn with_page_index(index: Arc<crate::RunningIndex>) -> Self {
        Self {
            table: std::sync::OnceLock::new(),
            pages: Some(index),
            ..Self::default()
        }
    }

    /// The value element `idx` assigns to the named string `name`, and
    /// whether it is full, built once.
    fn assigned(
        &self,
        document: &Document,
        cascade: &CascadeResult,
        idx: usize,
        name: &str,
    ) -> Option<(Arc<str>, bool)> {
        let key = (idx, SmolStr::new(name));
        let lock = || {
            self.assigned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some((value, full)) = lock().get(&key) {
            return Some((Arc::clone(value), *full));
        }
        // Built without the lock, so that boxes resolved in parallel do not
        // wait on each other; a value built twice is the same.
        let (value, full) = string_set_text(document, cascade, idx, name)?;
        let (value, full) = lock().entry(key).or_insert((value.into(), full)).clone();
        Some((value, full))
    }

    fn table(&self, document: &Document, cascade: &CascadeResult) -> &NamedValues {
        self.table
            .get_or_init(|| NamedValues::build(document, cascade, self.pages.is_none()))
    }
}

impl NamedValues {
    /// `with_strings` also collects the document-wide `string-set` values,
    /// which a table that follows a page index does not use.
    fn build(document: &Document, cascade: &CascadeResult, with_strings: bool) -> Self {
        // The last element in document order with a running template of a
        // name, and the last `string-set` entry of a name.
        let mut last_elements = std::collections::HashMap::<&SmolStr, usize>::new();
        let mut last_strings =
            std::collections::HashMap::<&SmolStr, (usize, &[ContentComponent])>::new();
        // Tree order, not arena order: nodes moved or inserted after parsing
        // sit in the arena by when they were created.
        let in_document = document.preorder(document.root_index()).filter(|&idx| {
            document
                .nodes
                .get(idx)
                .is_some_and(|node| node.is_in_document())
        });
        for idx in in_document {
            let computed = &cascade.computed[idx];
            for template in &computed.running_templates {
                last_elements.insert(&template.name, idx);
            }
            if with_strings {
                for (name, components) in computed.string_set.iter() {
                    last_strings.insert(name, (idx, components.as_slice()));
                }
            }
        }
        let elements = last_elements
            .into_iter()
            .map(|(name, idx)| (name.clone(), element_string_text(document, idx)))
            .collect();
        // Counters are only read for the document that sets strings.
        let snapshots = (!last_strings.is_empty())
            .then(|| document.shared_compact_counter_snapshots(cascade).ok())
            .flatten();
        let strings = last_strings
            .into_iter()
            .map(|(name, (idx, components))| {
                let value = string_set_value(
                    document,
                    idx,
                    components,
                    &element_counters(snapshots.as_deref(), idx),
                    &cascade.counter_styles,
                );
                (name.clone(), value)
            })
            .collect();
        Self { elements, strings }
    }
}

/// Select the same source as the running box, including for the flattened
/// text used for measuring it. Without page data retain the document fallback.
fn running_element_value<'v>(
    document: &Document,
    cascade: &CascadeResult,
    values: &'v MarginBoxNamedValues,
    name: &str,
    fetch: StringFetchMode,
    page: u32,
) -> (NamedText<'v>, bool) {
    if let Some(index) = &values.pages {
        let Some(node) = index.select(name, fetch, page) else {
            return (NamedText::Borrowed(""), false);
        };
        let id = node.0 as usize;
        let lock = || {
            values
                .running
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some((value, cut)) = lock().get(&id) {
            return (NamedText::Shared(Arc::clone(value)), *cut);
        }
        let (text, cut) = element_string_text(document, id);
        let (value, cut) = lock().entry(id).or_insert((text.into(), cut)).clone();
        return (NamedText::Shared(value), cut);
    }
    values
        .table(document, cascade)
        .elements
        .get(name)
        .map_or((NamedText::Borrowed(""), false), |(text, cut)| {
            (NamedText::Borrowed(text), *cut)
        })
}

/// The value a page-margin `string(<name>, <fetch>)` reference shows on page
/// `page` (CSS GCPM 3 §1.1.2).
///
/// With the page index of [`MarginBoxNamedValues::with_page_index`] the
/// assignment is chosen by `fetch` among those of the page, falling back to
/// the entry value carried over from the earlier pages. Without it the pages
/// are unknown, and this is the last `string-set` value in document order.
/// The flag tells whether the value is full.
fn named_string_value<'v>(
    document: &Document,
    cascade: &CascadeResult,
    values: &'v MarginBoxNamedValues,
    name: &str,
    fetch: StringFetchMode,
    page: u32,
) -> (NamedText<'v>, bool) {
    if let Some(index) = &values.pages {
        return index
            .select_string(name, fetch, page)
            .and_then(|node| values.assigned(document, cascade, node.0 as usize, name))
            .map_or((NamedText::Borrowed(""), false), |(text, full)| {
                (NamedText::Shared(text), full)
            });
    }
    values
        .table(document, cascade)
        .strings
        .get(name)
        .map_or((NamedText::Borrowed(""), false), |(text, full)| {
            (NamedText::Borrowed(text), *full)
        })
}

/// A named string value, borrowed from the document-wide table or shared
/// with the page-indexed cache.
enum NamedText<'v> {
    Borrowed(&'v str),
    Shared(Arc<str>),
}

impl NamedText<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Shared(text) => text,
        }
    }
}

/// How many characters per decimal digit a deferred page count placeholder
/// may take in its counter style; Roman numerals take up to four.
const MAX_PLACEHOLDER_WIDENING: usize = 4;

/// The generated content of a margin box as text, with what is not text.
struct ResolvedContent {
    text: String,
    /// The placeholders of values not known yet, as ranges of `text`.
    deferred: Vec<(Range<usize>, CounterStyle)>,
    /// The images of the content in order, with the byte offset of `text` each
    /// one is inserted at and the density its `image-set()` option was
    /// written for.
    images: Vec<(usize, String, ImageDensity)>,
}

#[allow(clippy::too_many_arguments)]
fn resolved_margin_content(
    components: &[ContentComponent],
    document: &Document,
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    rule: &PageMarginBoxCascadeResult,
    context: MarginBoxPageContext,
    quotes: &[(SmolStr, SmolStr)],
    quotes_auto: bool,
    values: &MarginBoxNamedValues,
) -> ResolvedContent {
    let mut deferred = Vec::new();
    let mut images = Vec::new();
    let mut text = String::new();
    let mut quote_depth = QuoteDepth::default();
    let mut push_counter = |text: &mut String, name: &str, style: &CounterStyle| {
        let start = text.len();
        let value = margin_counter_value(cascade, page, rule, name, context);
        let mut formatted = format_counter(value, style, &cascade.counter_styles);
        let is_deferred = name == "pages" && context.page_count_deferred;
        if is_deferred {
            // The placeholder is a large number. Styles such as `symbolic`
            // grow linearly with the value, so a placeholder far longer than
            // its decimal form is shown in decimal; the slot's final text
            // still uses the requested style. An empty placeholder is shown
            // in decimal too, so the slot keeps glyphs that mark where the
            // final text goes.
            let decimal = value.to_string();
            if formatted.is_empty()
                || formatted.chars().count() > MAX_PLACEHOLDER_WIDENING * decimal.len()
            {
                formatted = decimal;
            }
        }
        // A counter value is not cut: one that does not fit ends the text.
        if text.len() + formatted.len() > MAX_GENERATED_TEXT_BYTES {
            return false;
        }
        text.push_str(&formatted);
        if is_deferred {
            deferred.push((start..text.len(), style.clone()));
        }
        text.len() < MAX_GENERATED_TEXT_BYTES
    };
    // The text keeps at most `MAX_GENERATED_TEXT_BYTES`: content lists can
    // repeat `element()` and `string()` without limit. Once an item is cut
    // or left out the text is full, so it stays a prefix: the text items
    // after it add nothing, while the images after them still count.
    let push = |text: &mut String, value: &str| push_capped(text, value, MAX_GENERATED_TEXT_BYTES);
    let mut full = false;
    for component in components {
        let room = match component {
            ContentComponent::Literal(value) if !full => push(&mut text, value.as_str()),
            ContentComponent::Counter { name, style } if !full => {
                push_counter(&mut text, name.as_str(), style)
            }
            ContentComponent::Counters {
                name,
                separator,
                style,
            } if !full => {
                // A page-margin context has one counter scope in this
                // implementation.  The separator is retained for the
                // single-value fallback; nested author scopes are future work.
                let _ = separator;
                push_counter(&mut text, name.as_str(), style)
            }
            ContentComponent::Element { name, fetch } if !full => {
                let (value, cut) = running_element_value(
                    document,
                    cascade,
                    values,
                    name.as_str(),
                    *fetch,
                    context.page_index,
                );
                // Text the walk left out ends the text, so it stays a prefix.
                push(&mut text, value.as_str()) && !cut
            }
            ContentComponent::String { name, fetch } if !full => {
                let (value, value_full) = named_string_value(
                    document,
                    cascade,
                    values,
                    name.as_str(),
                    *fetch,
                    context.page_index,
                );
                // A full named string ends the text, so it stays a prefix.
                push(&mut text, value.as_str()) && !value_full
            }
            // A quote still moves the nesting depth once the text is full.
            ContentComponent::Quote(keyword) => {
                let auto =
                    quotes_auto.then(|| crate::generated_content::page_quote_marks(document));
                let quote = quote_depth.apply(*keyword, quotes, auto);
                full || push(&mut text, quote)
            }
            // An image goes in the line of the text where it is listed.
            ContentComponent::Image { url, density }
                if images.len() < crate::generated_content::MAX_GENERATED_IMAGES =>
            {
                images.push((text.len(), url.clone(), *density));
                true
            }
            // Attributes and target-dependent content need a document-wide
            // generated-content pass. They remain absent rather than leaking
            // their function spelling. Text items after a full text land
            // here too.
            _ => true,
        };
        full |= !room;
    }
    ResolvedContent {
        text,
        deferred,
        images,
    }
}

fn margin_box_content(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    rule: &PageMarginBoxCascadeResult,
    style: &ComputedValues,
    context: MarginBoxPageContext,
    values: &MarginBoxNamedValues,
) -> (
    String,
    Vec<DeferredSlot>,
    Vec<(usize, String, ImageDensity)>,
) {
    let ResolvedContent {
        text,
        deferred,
        images,
    } = resolved_margin_content(
        &style.content,
        document,
        cascade,
        page,
        rule,
        context,
        &style.quotes,
        style.quotes_auto,
        values,
    );
    let registry = (!deferred.is_empty()).then(|| {
        Arc::new(fallback_chains(
            &cascade.counter_styles,
            deferred.iter().map(|(_, style)| style),
        ))
    });
    let deferred = deferred
        .into_iter()
        .map(|(range, style)| DeferredSlot {
            value: DeferredValue::PageCount,
            range,
            style,
            registry: Arc::clone(registry.as_ref().expect("created for deferred slots")),
        })
        .collect();
    (text, deferred, images)
}

/// The rules of `registry` that formatting in `styles` can reach: each named
/// style and its `fallback` chain. A deferred slot keeps these rather than a
/// copy of every rule the document defines.
fn fallback_chains<'s>(
    registry: &CounterStyleRegistry,
    styles: impl Iterator<Item = &'s CounterStyle>,
) -> CounterStyleRegistry {
    let mut chains = CounterStyleRegistry::new();
    for style in styles {
        let CounterStyle::Named(name) = style else {
            continue;
        };
        let mut next = Some(SmolStr::new(author_style_name(registry, name)));
        while let Some(name) = next.take() {
            if chains.get(&name).is_some() {
                break;
            }
            let Some(rule) = registry.get(&name) else {
                break;
            };
            next = Some(rule.fallback.clone());
            chains.insert(rule.clone());
        }
    }
    chains
}

/// The used solid borders of a margin box in top/right/bottom/left order;
/// other styles are not drawn.
fn margin_box_borders(style: &ComputedValues) -> [Option<(f32, CssColor)>; 4] {
    let side = |border: &ComputedBorder| {
        if border.style() != BorderStyle::Solid {
            return None;
        }
        let width = finite_or_zero(border.width().px()).max(0.0);
        let color = match border.color {
            BorderColor::Resolved(value) => value,
            _ => style.color,
        };
        (width > 0.0).then_some((width, color))
    };
    let border = &style.border;
    [
        side(&border.top),
        side(&border.right),
        side(&border.bottom),
        side(&border.left),
    ]
}

#[allow(clippy::too_many_arguments)]
fn margin_box_spec(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    rule: &PageMarginBoxCascadeResult,
    width_basis: f32,
    height_basis: f32,
    context: MarginBoxPageContext,
    values: &MarginBoxNamedValues,
) -> Option<MarginBoxSpec> {
    let style = cascade.margin_box_style(page, rule);
    let components: &[ContentComponent] = &style.content;
    // `content: none` / `normal` suppress the margin box itself, including
    // its background. The explicit `none` sentinel and the initial empty
    // list are both handled here. An authored empty
    // string is a one-component list and must still establish the box.
    let has_explicit_none = components
        .iter()
        .any(|c| matches!(c, ContentComponent::None));
    if components.is_empty() || has_explicit_none {
        return None;
    }
    let (content, deferred, content_images) =
        margin_box_content(document, cascade, page, rule, &style, context, values);
    // An image whose size is not known could not be loaded; it represents
    // nothing (CSS Content 3 §2.2).
    let (image_urls, images): (Vec<_>, Vec<_>) = content_images
        .into_iter()
        .filter_map(|(offset, url, density)| {
            let size = document.margin_box_image_size_at(&url, density)?;
            Some((
                url,
                StandaloneImage {
                    offset,
                    width: size.width,
                    height: size.height,
                },
            ))
        })
        .unzip();
    // A zero size still shapes, at a size too small to see.
    let font_size = style.font_size.px().max(0.1);
    let text_color = style.color;
    // Margins and paddings resolve as the edge layout has always taken
    // them: vertical margins against the strip height, everything else
    // against its width.
    // Margins may be negative; `auto` margins are distributed by the edge
    // layout.
    let margin_px = |value, basis| length_or_auto_px(value, basis).unwrap_or(0.0);
    let margin = [
        margin_px(&style.margin.top, height_basis),
        margin_px(&style.margin.right, width_basis),
        margin_px(&style.margin.bottom, height_basis),
        margin_px(&style.margin.left, width_basis),
    ];
    let margin_auto = [
        &style.margin.top,
        &style.margin.right,
        &style.margin.bottom,
        &style.margin.left,
    ]
    .map(|value| matches!(value, ComputedLengthPercentageOrAuto::Auto));
    let padding_px = |value: &raikiri_style::ComputedPadding| {
        finite_or_zero(value.resolve(width_basis)).max(0.0)
    };
    let padding = [
        padding_px(&style.padding.top),
        padding_px(&style.padding.right),
        padding_px(&style.padding.bottom),
        padding_px(&style.padding.left),
    ];
    let background = (style.background_color.a != 0).then_some(style.background_color);
    let background_layers = margin_box_background_layers(&style);
    let background_image_lime = background_layers
        .iter()
        .any(|layer| layer.url.ends_with("/green.png") || layer.url == "green.png");
    let border = margin_box_borders(&style);
    let width = length_or_auto_px(&style.width, width_basis).map(|width| width.max(0.0));
    let height = length_or_auto_px(&style.height, height_basis).map(|height| height.max(0.0));
    let width_keyword = size_keyword(&style.width, width_basis);
    let height_keyword = size_keyword(&style.height, height_basis);
    let alignment = match style.text_align {
        TextAlign::Right => StandaloneAlign::Right,
        TextAlign::End => StandaloneAlign::End,
        TextAlign::Justify => StandaloneAlign::Justify,
        TextAlign::Center => StandaloneAlign::Center,
        TextAlign::Left => StandaloneAlign::Left,
        _ => StandaloneAlign::Start,
    };
    // Only `top`, `middle` and `bottom` place the text within the box. Table
    // cells treat the baseline-relative keywords as their top placement, and
    // `text-bottom` is kept as an alias of `bottom`.
    let vertical_align = match style.vertical_align {
        VerticalAlign::Middle => MarginTextVerticalAlign::Middle,
        VerticalAlign::Bottom | VerticalAlign::TextBottom => MarginTextVerticalAlign::Bottom,
        _ => MarginTextVerticalAlign::Top,
    };
    let mut text_style = text_style(font_size, &style.font_family);
    // A unitless `line-height` multiplies the box's own font size, which can
    // be below the floor the shaping size above is raised to.
    text_style.line_height = match crate::layout::ifc::style::line_height_of(&style.line_height) {
        shodo::style::LineHeight::Number(number) => {
            shodo::style::LineHeight::Px(number * finite_or_zero(style.font_size.px()).max(0.0))
        }
        other => other,
    };
    text_style.writing_mode = match style.cssom_writing_mode {
        WritingMode::VerticalRl => shodo::geometry::WritingMode::VerticalRl,
        WritingMode::VerticalLr => shodo::geometry::WritingMode::VerticalLr,
        WritingMode::SidewaysRl => shodo::geometry::WritingMode::SidewaysRl,
        WritingMode::SidewaysLr => shodo::geometry::WritingMode::SidewaysLr,
        _ => shodo::geometry::WritingMode::HorizontalTb,
    };
    text_style.text_orientation = match style.text_orientation {
        raikiri_style::property::TextOrientation::Upright => shodo::style::TextOrientation::Upright,
        raikiri_style::property::TextOrientation::Sideways => {
            shodo::style::TextOrientation::Sideways
        }
        _ => shodo::style::TextOrientation::Mixed,
    };
    text_style.direction = match style.direction {
        raikiri_style::property::Direction::Rtl => shodo::geometry::Direction::Rtl,
        _ => shodo::geometry::Direction::Ltr,
    };
    Some(MarginBoxSpec {
        slot: rule.slot,
        content,
        deferred,
        background,
        background_clip: style.final_background_clip(),
        background_layers,
        background_layer_count: style.background_layers().len().max(1),
        background_image_lime,
        image_urls,
        images,
        border,
        margin_auto,
        margin,
        padding,
        width,
        height,
        width_keyword,
        height_keyword,
        text_color,
        text_shadows: margin_box_text_shadows(&style),
        decoration: element_decoration(margin_text_root(rule.slot), &style, 0.0),
        overflow: style.overflow,
        overflow_clip_margin: style.overflow_clip_margin,
        z_index: match style.z_index {
            ZIndexValue::Integer(level) => level,
            // `auto` is level 0, and so is any value that is not a level.
            _ => 0,
        },
        text_style,
        alignment,
        vertical_align,
        // `element()` cannot be combined with other content values (CSS
        // GCPM 3 §1.2.1). A combined value keeps its flattened text and
        // shows no running element.
        running: match components {
            [ContentComponent::Element { name, fetch }] => Some((name.clone(), *fetch)),
            _ => None,
        },
    })
}

/// The used box of `spec` with border box `rect`, its text shaped and
/// placed inside the content box. `None` when the box has no area.
fn place_margin_box(
    document: &Document,
    spec: &MarginBoxSpec,
    rect: PaintRect,
) -> Option<MarginBox> {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let [border_top, border_right, border_bottom, border_left] = spec.border_widths();
    let content_x = rect.x + border_left + spec.padding[3];
    let content_y = rect.y + border_top + spec.padding[0];
    let content_width =
        (rect.width - border_left - border_right - spec.padding[1] - spec.padding[3]).max(0.0);
    let content_height =
        (rect.height - border_top - border_bottom - spec.padding[0] - spec.padding[2]).max(0.0);
    let running = spec.running.as_ref().map(|(name, fetch)| MarginBoxRunning {
        name: name.clone(),
        fetch: *fetch,
        content_box: PaintRect::new(content_x, content_y, content_width, content_height),
        block_align: match spec.vertical_align {
            MarginTextVerticalAlign::Top => 0.0,
            MarginTextVerticalAlign::Middle => 0.5,
            MarginTextVerticalAlign::Bottom => 1.0,
        },
    });
    let text = place_margin_text(
        document,
        spec,
        content_x,
        content_y,
        content_width,
        content_height,
    );
    let content_images = text.as_ref().map_or_else(Vec::new, |text| {
        let (x, y) = text.origin();
        text.shaped()
            .images()
            .into_iter()
            .filter_map(|(index, rect)| {
                Some(MarginBoxContentImage {
                    url: spec.image_urls.get(index)?.clone(),
                    rect: PaintRect::new(rect.x + x, rect.y + y, rect.width, rect.height),
                })
            })
            .collect()
    });
    let border = |side: Option<(f32, CssColor)>| {
        side.map(|(width, color)| {
            MarginBoxBorder::new(width.min(rect.width).min(rect.height), color)
        })
    };
    let borders = spec.border.map(border);
    let padding = PaintInsets::new(
        spec.padding[0],
        spec.padding[1],
        spec.padding[2],
        spec.padding[3],
    );
    let overflow_clip = (spec.overflow.x != OverflowValue::Visible
        || spec.overflow.y != OverflowValue::Visible)
        .then(|| {
            let [top, right, bottom, left] =
                borders.map(|side| side.map_or(0.0, |side| side.width));
            OverflowClipGeometry::square(
                spec.overflow,
                spec.overflow_clip_margin,
                PaintInsets::new(top, right, bottom, left),
                padding,
            )
            .at(rect)
        });
    Some(MarginBox {
        slot: spec.slot,
        rect,
        content: spec.content.clone(),
        deferred: spec.deferred.clone(),
        color: spec.text_color,
        text_shadows: spec.text_shadows.clone(),
        background_color: spec.background,
        background_clip: spec.background_clip,
        background_layers: spec.background_layers.clone(),
        background_layer_count: spec.background_layer_count,
        borders,
        padding,
        text,
        z_index: spec.z_index,
        overflow_clip,
        running,
        lime_background: spec.background_image_lime,
        content_images,
    })
}

/// Shape the content inside the content box at (`x`, `y`) and align it.
/// Inline alignment is part of the shaped glyph positions; the cross-axis
/// alignment follows block progression.
fn place_margin_text(
    document: &Document,
    spec: &MarginBoxSpec,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Option<MarginBoxText> {
    if !spec.has_content() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let style = &spec.text_style;
    let vertical = style.writing_mode.is_vertical();
    let inline_size = if vertical { height } else { width };
    let shaped = spec.shape(document, Some(inline_size), spec.alignment)?;
    // Text that is thicker than the box has negative free space, which
    // `bottom` and `middle` take as well: the text ends flush with the end of
    // the block axis, or overflows on both sides, and not on the end side
    // alone.
    let offset = |free: f32| match spec.vertical_align {
        MarginTextVerticalAlign::Top => 0.0,
        MarginTextVerticalAlign::Middle => free * 0.5,
        MarginTextVerticalAlign::Bottom => free,
    };
    let origin = if vertical {
        let shift = offset(width - shaped.width());
        let from_right = matches!(
            style.writing_mode,
            shodo::geometry::WritingMode::VerticalRl | shodo::geometry::WritingMode::SidewaysRl
        );
        let offset_x = if from_right {
            width - shaped.width() - shift
        } else {
            shift
        };
        (x + offset_x, y)
    } else {
        (x, y + offset(height - shaped.height()))
    };
    Some(MarginBoxText {
        shaped,
        origin,
        decoration: spec.decoration,
    })
}

fn margin_box_rule(
    page: &raikiri_style::PageCascadeResult,
    slot: PageMarginBoxSlot,
) -> Option<PageMarginBoxCascadeResult> {
    page.cascade_margin_box(slot)
}

/// The authored URLs of the images that the margin boxes `rules` show with
/// `content`, in rule order, at most [`MAX_GENERATED_IMAGES`] per box.
///
/// [`MAX_GENERATED_IMAGES`]: crate::generated_content::MAX_GENERATED_IMAGES
#[doc(hidden)]
pub fn margin_box_content_image_urls(rules: &[PageMarginBoxCascadeResult]) -> Vec<String> {
    let mut urls = Vec::new();
    for rule in rules {
        let winning = rule
            .declarations
            .iter()
            .rfind(|declaration| declaration.value().key() == PropertyKey::Content);
        let Some(PropertyValue::Content(components)) =
            winning.map(|declaration| declaration.value())
        else {
            continue;
        };
        urls.extend(
            components
                .iter()
                .filter_map(|component| match component {
                    ContentComponent::Image { url, .. } => Some(url.clone()),
                    _ => None,
                })
                .take(crate::generated_content::MAX_GENERATED_IMAGES),
        );
    }
    urls
}

/// [`margin_box_content_image_urls`] for the margin boxes of `page`.
#[doc(hidden)]
pub fn page_margin_box_content_image_urls(page: &PageCascadeResult) -> Vec<String> {
    let mut slots = Vec::new();
    for rule in page.margin_boxes() {
        if !slots.contains(&rule.slot) {
            slots.push(rule.slot);
        }
    }
    let rules: Vec<_> = slots
        .into_iter()
        .filter_map(|slot| margin_box_rule(page, slot))
        .collect();
    margin_box_content_image_urls(&rules)
}

impl Document {
    /// Record the sizes of the images that the margin boxes of `page` show
    /// with `content: url()`, so that the boxes can lay them out. The pixels
    /// come from `source`, which must already hold the images; one it does not
    /// know represents nothing (CSS Content 3 §2.2). Relative URLs resolve
    /// against `base_url`.
    ///
    /// Margin boxes are laid out one page at a time, after the document, and
    /// a page's boxes can differ from another's, so this adds to what earlier
    /// calls recorded rather than replacing it. An image it names again takes
    /// the size `source` gives it now.
    pub fn prepare_margin_box_images(
        &mut self,
        page: &PageCascadeResult,
        source: &dyn ImagePixelSource,
        base_url: Option<&url::Url>,
    ) {
        self.prepare_margin_box_image_urls(
            &page_margin_box_content_image_urls(page),
            source,
            base_url,
        );
    }

    /// [`Self::prepare_margin_box_images`] for the authored `urls` of the
    /// images, as `margin_box_content_image_urls` lists them.
    pub fn prepare_margin_box_image_urls(
        &mut self,
        urls: &[String],
        source: &dyn ImagePixelSource,
        base_url: Option<&url::Url>,
    ) {
        for raw in urls {
            let intrinsic = crate::image_url::authored_image_url(raw, base_url)
                .and_then(|url| source.intrinsic_size(&url))
                .filter(|intrinsic| margin_box_image_size(*intrinsic).is_some());
            // The latest source decides: an image that was loaded before and
            // is gone now represents nothing.
            match intrinsic {
                Some(intrinsic) => {
                    self.margin_box_images.insert(raw.clone(), intrinsic);
                }
                None => {
                    self.margin_box_images.remove(raw);
                }
            }
        }
    }

    /// The size a margin box gives the image authored as `url` in its
    /// `content`, from [`Self::prepare_margin_box_images`]. `None` for an
    /// image that could not be loaded, which represents nothing.
    pub fn margin_box_image_size(&self, url: &str) -> Option<raikiri_traits::ImageRasterSize> {
        self.margin_box_image_size_at(url, ImageDensity::ONE)
    }

    /// [`Self::margin_box_image_size`] of an image an `image-set()` option
    /// wrote for `density`: its natural dimensions are divided by the density
    /// before a missing one falls back to the default object size.
    fn margin_box_image_size_at(
        &self,
        url: &str,
        density: ImageDensity,
    ) -> Option<raikiri_traits::ImageRasterSize> {
        let intrinsic = self.margin_box_images.get(url)?;
        margin_box_image_size(intrinsic.at_density(density))
    }
}

/// The size a margin box gives an image of natural dimensions `intrinsic`,
/// or `None` when it has no area, as an image that represents nothing.
fn margin_box_image_size(
    intrinsic: raikiri_traits::ImageIntrinsicSize,
) -> Option<raikiri_traits::ImageRasterSize> {
    Some(crate::document::content_image_size(intrinsic, None)).filter(|size| {
        size.width.is_finite() && size.height.is_finite() && size.width > 0.0 && size.height > 0.0
    })
}

fn margin_box_text_width(
    document: &Document,
    spec: &MarginBoxSpec,
    content_height: Option<f32>,
) -> f32 {
    let inline_size = if spec.text_style.writing_mode.is_vertical() {
        content_height.or(spec.height)
    } else {
        None
    };
    let measured = spec
        .shape(document, inline_size, StandaloneAlign::Start)
        .map_or(0.0, |text| text.width());
    measured.max(text_width_floor(spec)).max(0.0)
}

/// The least width text takes: a font size, once it has anything but
/// collapsible white space.
fn text_width_floor(spec: &MarginBoxSpec) -> f32 {
    let non_collapsible_content = spec
        .content
        .chars()
        .any(|character| !character.is_whitespace() || character == '\u{a0}');
    // Keep the running slot addressable beside a nonempty neighbour
    // even when first-except suppresses this page's flattened text.
    if non_collapsible_content || spec.running.is_some() {
        spec.text_style.font_size.max(0.0)
    } else {
        0.0
    }
}

/// The content width of `spec`: that of its text and images on a single line.
fn margin_box_content_width(
    document: &Document,
    spec: &MarginBoxSpec,
    available_height: f32,
) -> f32 {
    // Match the actual content height used by the horizontal margin strip.
    // Vertical text may need multiple columns within that inline constraint.
    let content_height = spec
        .fixed_content_size(Axis::Vertical, available_height)
        .max(0.0);
    margin_box_text_width(document, spec, Some(content_height))
}

/// The lines of `text` that are lines of the box.
///
/// A line feed that ends the text ends its last line; it does not start
/// another one. The shaper still adds an empty line after it, with no height,
/// which is not a line of the box. An empty line between two feeds has a
/// height and is one.
fn box_lines(text: &StandaloneText) -> &[shodo::Line] {
    let lines = text.lines();
    let after_last_feed = lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty());
    &lines[..lines.len() - usize::from(after_last_feed)]
}

/// The content height of `spec`: its content on as many lines as it takes at
/// the width the box has in a column of `cross_size`.
fn margin_box_content_height(document: &Document, spec: &MarginBoxSpec, cross_size: f32) -> f32 {
    if !spec.has_content() {
        return 0.0;
    }
    if spec.text_style.writing_mode.is_vertical() {
        spec.shape(document, None, StandaloneAlign::Start)
            .map_or(0.0, |text| text.height())
    } else if !spec.images.is_empty() {
        // A line is as tall as its images make it, so the lines are measured
        // rather than counted.
        let column_width = spec.fixed_content_size(Axis::Horizontal, cross_size);
        spec.shape(
            document,
            (column_width > 0.0).then_some(column_width),
            StandaloneAlign::Start,
        )
        .map_or(0.0, |text| {
            box_lines(&text).iter().map(shodo::Line::block_size).sum()
        })
    } else {
        let explicit_lines = spec
            .content
            .trim_end_matches('\n')
            .split('\n')
            .count()
            .max(1) as f32;
        // Text wraps where the box is as wide as the column; a box with no
        // width to wrap in keeps the lines its text breaks into by itself.
        let column_width = spec.fixed_content_size(Axis::Horizontal, cross_size);
        let line_count = spec
            .shape(
                document,
                (column_width > 0.0).then_some(column_width),
                StandaloneAlign::Start,
            )
            .map_or(explicit_lines, |text| box_lines(&text).len().max(1) as f32);
        let font_size = spec.text_style.font_size.max(0.0);
        // Unitless numbers were already resolved against the box's own font
        // size when the spec was built.
        let line_height = match spec.text_style.line_height {
            shodo::style::LineHeight::Px(px) => px,
            _ => font_size,
        };
        line_count * line_height.max(0.0)
    }
}

/// One side of the page-margin area: the three slots along it, in
/// layout order, and the axis they are laid out along.
#[derive(Clone, Copy, Debug)]
struct Edge {
    slots: [PageMarginBoxSlot; 3],
    axis: Axis,
}

const TOP_EDGE: Edge = Edge {
    slots: [
        PageMarginBoxSlot::TopLeft,
        PageMarginBoxSlot::TopCenter,
        PageMarginBoxSlot::TopRight,
    ],
    axis: Axis::Horizontal,
};

const BOTTOM_EDGE: Edge = Edge {
    slots: [
        PageMarginBoxSlot::BottomLeft,
        PageMarginBoxSlot::BottomCenter,
        PageMarginBoxSlot::BottomRight,
    ],
    axis: Axis::Horizontal,
};

const LEFT_EDGE: Edge = Edge {
    slots: [
        PageMarginBoxSlot::LeftTop,
        PageMarginBoxSlot::LeftMiddle,
        PageMarginBoxSlot::LeftBottom,
    ],
    axis: Axis::Vertical,
};

const RIGHT_EDGE: Edge = Edge {
    slots: [
        PageMarginBoxSlot::RightTop,
        PageMarginBoxSlot::RightMiddle,
        PageMarginBoxSlot::RightBottom,
    ],
    axis: Axis::Vertical,
};

/// The sizes a box asks for along an edge: its outer min-content and
/// max-content size, which are equal for a box with a specified size.
#[derive(Clone, Copy, Debug)]
struct EdgeExtent {
    min: f32,
    max: f32,
}

impl EdgeExtent {
    fn fixed(size: f32) -> Self {
        Self {
            min: size,
            max: size,
        }
    }
}

/// A width narrow enough to break margin box text at every break
/// opportunity, so that its widest line is the min-content size.
const MIN_CONTENT_PROBE: f32 = 0.01;

/// The outer max-content size of `spec` along the `axis` of its edge: its
/// specified size, or that of its text on a single line. `cross_size` is the
/// thickness of the page margin.
fn edge_max_size(document: &Document, spec: &MarginBoxSpec, axis: Axis, cross_size: f32) -> f32 {
    if spec.size(axis).is_some() {
        return spec.outer_size(axis, 0.0);
    }
    spec.frame(axis)
        .outer(edge_max_content(document, spec, axis, cross_size))
        .max(0.0)
}

/// The max-content size of the content box of `spec` along the `axis` of its
/// edge, which a negative margin can leave below what the outer size shows.
fn edge_max_content(document: &Document, spec: &MarginBoxSpec, axis: Axis, cross_size: f32) -> f32 {
    match axis {
        Axis::Horizontal => margin_box_content_width(document, spec, cross_size),
        Axis::Vertical => margin_box_content_height(document, spec, cross_size),
    }
}

/// The outer min-content size of `spec` along the `axis` of its edge, given
/// its `max` size: that of its text broken at every opportunity.
fn edge_min_size(document: &Document, spec: &MarginBoxSpec, axis: Axis, max: f32) -> f32 {
    match edge_min_content(document, spec, axis) {
        Some(content) => spec.frame(axis).outer(content).max(0.0).min(max),
        None => max,
    }
}

/// The content size of `spec` along the `axis` of its edge with its text
/// broken at every opportunity, or `None` where that is its max-content size.
fn edge_min_content(document: &Document, spec: &MarginBoxSpec, axis: Axis) -> Option<f32> {
    // Text can break at every opportunity along its inline axis. Across it,
    // the size is the same however narrow the box gets.
    let along_inline_axis = spec.text_style.writing_mode.is_vertical() == (axis == Axis::Vertical);
    if spec.size(axis).is_some() || !along_inline_axis || !spec.has_content() {
        return None;
    }
    let measured = spec
        .shape(document, Some(MIN_CONTENT_PROBE), StandaloneAlign::Start)
        .map_or(0.0, |text| match axis {
            Axis::Horizontal => text.width().max(text_width_floor(spec)),
            Axis::Vertical => text.height(),
        });
    Some(measured.max(0.0))
}

/// The content size along `axis` that the sizing `keyword` of `spec` asks for
/// (CSS Sizing 3 §5): its min-content or max-content size, or the space the
/// containing block has kept between the two. `available` is the length of the
/// containing block along `axis` and `cross_size` the one across it. The box
/// has no size of its own along `axis` yet.
fn keyword_content_size(
    document: &Document,
    spec: &MarginBoxSpec,
    axis: Axis,
    keyword: SizeKeyword,
    available: f32,
    cross_size: f32,
) -> f32 {
    let frame = spec.frame(axis).outer(0.0);
    // Work on the content box throughout: an outer size clamped at zero by
    // negative margins cannot be turned back into the content size.
    let max = edge_max_content(document, spec, axis, cross_size).max(0.0);
    if keyword == SizeKeyword::MaxContent {
        return max;
    }
    // The text is measured once more, at its narrowest, only for the keywords
    // that can end up below the max-content size.
    let min = edge_min_content(document, spec, axis).map_or(max, |min| min.max(0.0).min(max));
    let fit = |space: f32| max.min(min.max(space));
    match keyword {
        SizeKeyword::FitContent => fit((available - frame).max(0.0)),
        SizeKeyword::FitContentOf(limit) => fit(limit),
        _ => min,
    }
}

/// The width and height of the containing block of the margin box in `slot`:
/// the page margin it lies in, less the corners at the ends of the edge for a
/// box that is not a corner.
fn slot_region(slot: PageMarginBoxSlot, page_box: PageBox, margins: PageMargins) -> (f32, f32) {
    let along_width = (page_box.width - margins.left - margins.right).max(0.0);
    let along_height = (page_box.height - margins.top - margins.bottom).max(0.0);
    match slot {
        PageMarginBoxSlot::TopLeft | PageMarginBoxSlot::TopCenter | PageMarginBoxSlot::TopRight => {
            (along_width, margins.top)
        }
        PageMarginBoxSlot::BottomLeft
        | PageMarginBoxSlot::BottomCenter
        | PageMarginBoxSlot::BottomRight => (along_width, margins.bottom),
        PageMarginBoxSlot::LeftTop
        | PageMarginBoxSlot::LeftMiddle
        | PageMarginBoxSlot::LeftBottom => (margins.left, along_height),
        PageMarginBoxSlot::RightTop
        | PageMarginBoxSlot::RightMiddle
        | PageMarginBoxSlot::RightBottom => (margins.right, along_height),
        PageMarginBoxSlot::TopLeftCorner => (margins.left, margins.top),
        PageMarginBoxSlot::TopRightCorner => (margins.right, margins.top),
        PageMarginBoxSlot::BottomLeftCorner => (margins.left, margins.bottom),
        PageMarginBoxSlot::BottomRightCorner => (margins.right, margins.bottom),
        _ => (page_box.width, page_box.height),
    }
}

/// The axis the boxes of `slot` are laid out along, or `None` for a corner.
fn slot_edge_axis(slot: PageMarginBoxSlot) -> Option<Axis> {
    [TOP_EDGE, BOTTOM_EDGE, LEFT_EDGE, RIGHT_EDGE]
        .into_iter()
        .find(|edge| edge.slots.contains(&slot))
        .map(|edge| edge.axis)
}

/// Settle the sizing keywords of `specs` to lengths wherever the page margins
/// are enough to do it.
///
/// The size along the axis the text runs along comes first, as it does not
/// depend on the other one; the size across it then follows from it. That
/// leaves out the size across the text of a box on an edge when it is
/// along the dimension the page margin fixes: it depends on how long the edge
/// makes the box, so [`with_fixed_axis_keyword`] settles it once the edge is
/// laid out.
fn resolve_size_keywords(
    document: &Document,
    specs: &mut [MarginBoxSpec],
    page_box: PageBox,
    margins: PageMargins,
) {
    for spec in specs {
        let (width_region, height_region) = slot_region(spec.slot, page_box, margins);
        let region = |axis: Axis| match axis {
            Axis::Horizontal => width_region,
            Axis::Vertical => height_region,
        };
        let inline = spec.inline_axis();
        let variable_axis = slot_edge_axis(spec.slot);
        for axis in [inline, inline.other()] {
            let Some(keyword) = spec.keyword(axis) else {
                continue;
            };
            if axis != inline && variable_axis.is_some_and(|variable| variable != axis) {
                continue;
            }
            let size = keyword_content_size(
                document,
                spec,
                axis,
                keyword,
                region(axis),
                region(axis.other()),
            );
            spec.set_size(axis, size);
        }
    }
}

/// `spec` with the sizing keyword along the fixed `axis` of its edge settled.
/// `variable_size` is the content size the edge gave the box along the other
/// axis, and `region` the thickness of the page margin.
fn with_fixed_axis_keyword<'s>(
    document: &Document,
    spec: &'s MarginBoxSpec,
    axis: Axis,
    variable_size: f32,
    region: f32,
) -> Cow<'s, MarginBoxSpec> {
    let Some(keyword) = spec.keyword(axis) else {
        return Cow::Borrowed(spec);
    };
    let mut sized = spec.clone();
    sized.set_size(axis.other(), variable_size);
    let size = keyword_content_size(document, &sized, axis, keyword, region, variable_size);
    sized.set_size(axis, size);
    Cow::Owned(sized)
}

/// The outer sizes of boxes that all have an `auto` size, as CSS Page 3
/// distributes `available` over them: from the max-content sizes if those
/// fit, else from the min-content sizes plus a share of the free space in
/// proportion to how far each box can grow, else from the min-content sizes
/// shrunk in proportion to themselves. When none of them has anything to
/// grow or shrink by, the space goes in proportion to `counts`, the number of
/// generated boxes each one stands for, so that empty boxes share an edge
/// equally. The `counts` add up to more than zero.
fn flex_fit(extents: &[EdgeExtent], counts: &[f32], available: f32) -> Vec<f32> {
    let max_total = extents.iter().map(|extent| extent.max).sum::<f32>();
    let min_total = extents.iter().map(|extent| extent.min).sum::<f32>();
    let (bases, factors, space): (Vec<f32>, Vec<f32>, f32) = if max_total < available {
        let maxes = extents.iter().map(|extent| extent.max).collect::<Vec<_>>();
        (maxes.clone(), maxes, available - max_total)
    } else {
        let mins = extents.iter().map(|extent| extent.min).collect::<Vec<_>>();
        let factors = if min_total < available {
            extents
                .iter()
                .map(|extent| extent.max - extent.min)
                .collect()
        } else {
            mins.clone()
        };
        (mins, factors, available - min_total)
    };
    let factor_total = factors.iter().sum::<f32>();
    let (factors, factor_total) = if factor_total > 0.0 {
        (factors, factor_total)
    } else {
        (counts.to_vec(), counts.iter().sum::<f32>())
    };
    bases
        .iter()
        .zip(&factors)
        .map(|(base, factor)| (base + space * factor / factor_total).max(0.0))
        .collect()
}

/// The boxes present on `edge`, in layout order, each with its outer size
/// along the edge. `available` is the length of the edge between the
/// corners and `cross_size` the thickness of the page margin.
///
/// Sizes follow CSS Page 3's variable dimension rules. Without a middle box,
/// a lone `auto` box takes what the other box leaves and two `auto` boxes
/// fit the edge together. With one, the middle box is sized against the
/// larger of the two side boxes doubled, which keeps it centered, and `auto`
/// side boxes take half of what it leaves each. Where that larger side box
/// has a size of its own, it has no space to give or take: it reserves twice
/// its size and the middle box takes all of the rest.
fn edge_track_sizes<'s>(
    document: &Document,
    specs: &'s [MarginBoxSpec],
    edge: Edge,
    available: f32,
    cross_size: f32,
) -> Vec<(&'s MarginBoxSpec, f32)> {
    let axis = edge.axis;
    let active: Vec<&MarginBoxSpec> = edge
        .slots
        .iter()
        .filter_map(|slot| specs.iter().find(|spec| spec.slot == *slot))
        .collect();
    let center = active.iter().position(|spec| spec.slot == edge.slots[1]);
    let maxes: Vec<f32> = active
        .iter()
        .map(|spec| edge_max_size(document, spec, axis, cross_size))
        .collect();
    // The min-content sizes only come into play once the max-content sizes
    // don't fit, so text is not measured a second time before that.
    let widest_side = [0, 2]
        .into_iter()
        .filter_map(|slot| active.iter().position(|spec| spec.slot == edge.slots[slot]))
        .map(|index| maxes[index])
        .fold(0.0, f32::max);
    let max_need = match center {
        Some(center) => maxes[center] + 2.0 * widest_side,
        None => maxes.iter().sum(),
    };
    let extents: Vec<EdgeExtent> = active
        .iter()
        .zip(&maxes)
        .map(|(spec, &max)| EdgeExtent {
            min: if max_need < available {
                max
            } else {
                edge_min_size(document, spec, axis, max)
            },
            max,
        })
        .collect();
    let is_auto = |index: usize| active[index].size(axis).is_none();
    let mut sizes = maxes;
    if let Some(center) = center {
        if is_auto(center) {
            // Of the two doubled sides, the larger one decides the size of
            // the middle box, so that the middle box can stay centered.
            let counts = [1.0, (active.len() - 1) as f32];
            let [from_start, from_end] = [0, 2].map(|slot| {
                let side = active.iter().position(|spec| spec.slot == edge.slots[slot]);
                let doubled = side.map_or(EdgeExtent::fixed(0.0), |index| EdgeExtent {
                    min: extents[index].min * 2.0,
                    max: extents[index].max * 2.0,
                });
                if side.is_some_and(|index| !is_auto(index)) {
                    // A side box with a size of its own has no space to
                    // give or take, so the middle box gets what it leaves.
                    [(available - doubled.max).max(0.0), doubled.max]
                } else {
                    let fitted = flex_fit(&[extents[center], doubled], &counts, available);
                    [fitted[0], fitted[1]]
                }
            });
            sizes[center] = if from_end[1] > from_start[1] {
                from_end[0]
            } else {
                from_start[0]
            };
        }
        for index in (0..active.len()).filter(|&index| index != center && is_auto(index)) {
            sizes[index] = ((available - sizes[center]) / 2.0).max(0.0);
        }
    } else {
        let autos: Vec<usize> = (0..active.len()).filter(|&index| is_auto(index)).collect();
        let fixed_total = (0..active.len())
            .filter(|&index| !is_auto(index))
            .map(|index| sizes[index])
            .sum::<f32>();
        match autos.as_slice() {
            [only] => sizes[*only] = (available - fixed_total).max(0.0),
            [_, _] => sizes = flex_fit(&extents, &[1.0, 1.0], available),
            _ => {}
        }
    }
    active.into_iter().zip(sizes).collect()
}

/// Where each of `tracks` starts along its edge, counted from the start of
/// the `available` length between the corners. CSS Page 3 puts the first slot
/// flush with the start, the middle one in the center and the last one flush
/// with the end, whichever of the other boxes are present.
fn edge_offsets(edge: Edge, tracks: &[(&MarginBoxSpec, f32)], available: f32) -> Vec<f32> {
    tracks
        .iter()
        .map(|&(spec, size)| {
            let free = available - size;
            match edge.slots.iter().position(|slot| *slot == spec.slot) {
                Some(0) => 0.0,
                Some(1) => free / 2.0,
                _ => free,
            }
        })
        .collect()
}

fn layout_horizontal_margin_boxes(
    document: &Document,
    specs: &[MarginBoxSpec],
    top: bool,
    page_width: f32,
    page_height: f32,
    margins: PageMargins,
    out: &mut Vec<MarginBox>,
) {
    let (edge, row_y, row_height) = if top {
        (TOP_EDGE, 0.0, margins.top)
    } else {
        (BOTTOM_EDGE, page_height - margins.bottom, margins.bottom)
    };
    if row_height <= 0.0 {
        return;
    }
    let available = (page_width - margins.left - margins.right).max(0.0);
    let tracks = edge_track_sizes(document, specs, edge, available, row_height);
    let offsets = edge_offsets(edge, &tracks, available);
    // A top box that is too tall for the strip is pushed against the page
    // area by dropping its top margin, and a bottom box by dropping its
    // bottom margin.
    let dropped = if top {
        DroppedMargin::Start
    } else {
        DroppedMargin::End
    };
    for (&(spec, outer_width), offset) in tracks.iter().zip(offsets) {
        let margin_left = spec.margin[3];
        let margin_right = spec.margin[1];
        let width = (outer_width - margin_left - margin_right).max(0.0);
        let paint_x = margins.left + offset + margin_left;
        let content_width = (outer_width - spec.frame(Axis::Horizontal).outer(0.0)).max(0.0);
        let sized =
            with_fixed_axis_keyword(document, spec, Axis::Vertical, content_width, row_height);
        let spec = &*sized;
        let vertical = spec.fixed_extent(Axis::Vertical, row_height, dropped);
        out.extend(place_margin_box(
            document,
            spec,
            PaintRect::new(paint_x, row_y + vertical.start, width, vertical.size()),
        ));
    }
}

fn layout_vertical_margin_boxes(
    document: &Document,
    specs: &[MarginBoxSpec],
    left: bool,
    page_width: f32,
    page_height: f32,
    margins: PageMargins,
    out: &mut Vec<MarginBox>,
) {
    let (edge, column_x, column_width) = if left {
        (LEFT_EDGE, 0.0, margins.left)
    } else {
        (RIGHT_EDGE, page_width - margins.right, margins.right)
    };
    if column_width <= 0.0 {
        return;
    }
    let available = (page_height - margins.top - margins.bottom).max(0.0);
    let tracks = edge_track_sizes(document, specs, edge, available, column_width);
    let offsets = edge_offsets(edge, &tracks, available);
    // A left box that is too wide for the column is pushed against the page
    // area by dropping its left margin, and a right box by dropping its right
    // margin.
    let dropped = if left {
        DroppedMargin::Start
    } else {
        DroppedMargin::End
    };
    for (&(spec, outer_height), offset) in tracks.iter().zip(offsets) {
        let margin_top = spec.margin[0];
        let margin_bottom = spec.margin[2];
        let height = (outer_height - margin_top - margin_bottom).max(0.0);
        let paint_y = margins.top + offset + margin_top;
        let content_height = (outer_height - spec.frame(Axis::Vertical).outer(0.0)).max(0.0);
        let sized = with_fixed_axis_keyword(
            document,
            spec,
            Axis::Horizontal,
            content_height,
            column_width,
        );
        let spec = &*sized;
        let horizontal = spec.fixed_extent(Axis::Horizontal, column_width, dropped);
        out.extend(place_margin_box(
            document,
            spec,
            PaintRect::new(
                column_x + horizontal.start,
                paint_y,
                horizontal.size(),
                height,
            ),
        ));
    }
}

/// Lay out the page-margin boxes of one page.
///
/// `cascade` is the element cascade the page was laid out with and `page`
/// the `@page` cascade of this page's context. Boxes come in drawing order
/// (CSS Page 3 §3.1): by ascending [`MarginBox::z_index`], and among boxes of
/// one level clockwise from the top-left corner. Boxes with `content: none`
/// or no area are left out.
#[doc(hidden)]
pub fn page_margin_boxes(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    page_box: PageBox,
    context: MarginBoxPageContext,
) -> Vec<MarginBox> {
    page_margin_boxes_with_values(
        document,
        cascade,
        page,
        page_box,
        context,
        &MarginBoxNamedValues::new(),
    )
}

/// [`page_margin_boxes`], reading `element()` and `string()` values from
/// `values`, so that the pages of one document share a single scan of it.
///
/// `values` must only ever be used with this `document` and `cascade`.
#[doc(hidden)]
pub fn page_margin_boxes_with_values(
    document: &Document,
    cascade: &CascadeResult,
    page: &PageCascadeResult,
    page_box: PageBox,
    context: MarginBoxPageContext,
    values: &MarginBoxNamedValues,
) -> Vec<MarginBox> {
    let margins = page_margins_for_page(page, page_box);
    if margins.is_zero() || page.margin_boxes().is_empty() {
        return Vec::new();
    }
    let mut specs = Vec::new();
    for slot in SLOTS {
        let Some(rule) = margin_box_rule(page, slot) else {
            continue;
        };
        // Percentages resolve against the containing block of the box: along
        // an edge the strip between the corners, not the full paper box. This
        // matters when two 50% top boxes are laid out between nonzero page
        // margins.
        let (width_basis, height_basis) = slot_region(slot, page_box, margins);
        if let Some(spec) = margin_box_spec(
            document,
            cascade,
            page,
            &rule,
            width_basis,
            height_basis,
            context,
            values,
        ) {
            specs.push(spec);
        }
    }

    // Each resolved slot produces at most one box. A streamed document
    // can keep these vectors for every page with a deferred page count.
    let mut out = Vec::with_capacity(specs.len());
    resolve_size_keywords(document, &mut specs, page_box, margins);
    layout_horizontal_margin_boxes(
        document,
        &specs,
        true,
        page_box.width,
        page_box.height,
        margins,
        &mut out,
    );
    layout_horizontal_margin_boxes(
        document,
        &specs,
        false,
        page_box.width,
        page_box.height,
        margins,
        &mut out,
    );
    layout_vertical_margin_boxes(
        document,
        &specs,
        true,
        page_box.width,
        page_box.height,
        margins,
        &mut out,
    );
    layout_vertical_margin_boxes(
        document,
        &specs,
        false,
        page_box.width,
        page_box.height,
        margins,
        &mut out,
    );

    for spec in &specs {
        let (x, y, cell_w, cell_h) = match spec.slot {
            PageMarginBoxSlot::TopLeftCorner => (0.0, 0.0, margins.left, margins.top),
            PageMarginBoxSlot::TopRightCorner => (
                page_box.width - margins.right,
                0.0,
                margins.right,
                margins.top,
            ),
            PageMarginBoxSlot::BottomLeftCorner => (
                0.0,
                page_box.height - margins.bottom,
                margins.left,
                margins.bottom,
            ),
            PageMarginBoxSlot::BottomRightCorner => (
                page_box.width - margins.right,
                page_box.height - margins.bottom,
                margins.right,
                margins.bottom,
            ),
            _ => continue,
        };
        // As for the edges, a corner of a page margin with no size has no box.
        if cell_w <= 0.0 || cell_h <= 0.0 {
            continue;
        }
        let (horizontal_dropped, vertical_dropped) = match spec.slot {
            PageMarginBoxSlot::TopLeftCorner => (DroppedMargin::Start, DroppedMargin::Start),
            PageMarginBoxSlot::TopRightCorner => (DroppedMargin::End, DroppedMargin::Start),
            PageMarginBoxSlot::BottomLeftCorner => (DroppedMargin::Start, DroppedMargin::End),
            _ => (DroppedMargin::End, DroppedMargin::End),
        };
        let horizontal = spec.fixed_extent(Axis::Horizontal, cell_w, horizontal_dropped);
        let vertical = spec.fixed_extent(Axis::Vertical, cell_h, vertical_dropped);
        let (x, y, width, height) = (
            x + horizontal.start,
            y + vertical.start,
            horizontal.size(),
            vertical.size(),
        );
        out.extend(place_margin_box(
            document,
            spec,
            PaintRect::new(x, y, width, height),
        ));
    }
    // The boxes were laid out edge by edge. They paint in `SLOTS` order, from
    // the top-left corner clockwise, and by `z-index` first. The sort is
    // stable and every slot occurs once.
    out.sort_by_key(|margin_box| (margin_box.z_index, slot_index(margin_box.slot)));
    out
}
