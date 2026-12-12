//! Shape text that is not part of a paragraph (page margin boxes, generated
//! pseudo-element text, list markers) with the inline engine and the
//! document's fonts.
//!
//! Font selection and line breaking use a small fixed style (normal weight,
//! preserved spaces), with the caller's writing mode, orientation and direction.

use crate::Document;
use crate::layout::ifc::style::map_font_family;
use raikiri_style::FontFamilyName;
use raikiri_traits::PaintRect;
use shodo::font::FontCollection;
use shodo::geometry::{Direction, PhysicalConverter, PhysicalSize, WritingMode};
use shodo::limits::Limits;
use shodo::node::{InlineEdges, NodeId, TextSource};
use shodo::style::{
    InlineStyle, LineHeight, LineOptions, ParagraphStyle, TextAlign, TextOrientation, TextWrapMode,
    WhiteSpaceCollapse,
};
use shodo::{
    AtomicSize, AtomicSizes, Fragment, LayoutContext, Line, Paragraph, ParagraphBuilder, RichText,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

/// Width handed to the line breaker when the caller wants one line.
const UNBOUNDED_WIDTH: f32 = 1.0e7;

/// Style of a standalone run.
#[derive(Clone, Debug, PartialEq)]
pub struct StandaloneStyle {
    /// The `font-family` list in order, as parsed: each entry keeps whether
    /// it is a generic keyword or a named family.
    pub families: Vec<FontFamilyName>,
    /// Font size in px; must be finite and positive.
    pub font_size: f32,
    /// Block and inline flow of the text.
    pub writing_mode: WritingMode,
    /// Orientation of characters in vertical flow.
    pub text_orientation: TextOrientation,
    /// Base inline direction; upright vertical text uses the engine's LTR flow.
    pub direction: Direction,
    /// Height of each line: `normal`, a length or a multiple of the font size.
    pub line_height: LineHeight,
}

impl Default for StandaloneStyle {
    fn default() -> Self {
        Self {
            families: Vec::new(),
            font_size: 16.0,
            writing_mode: WritingMode::HorizontalTb,
            text_orientation: TextOrientation::Mixed,
            direction: Direction::Ltr,
            line_height: LineHeight::Normal,
        }
    }
}

/// An image inside a standalone run, laid out as an atomic inline that sits on
/// the baseline of its line (CSS 2.1 §10.8.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandaloneImage {
    /// Byte offset in the text of the place the image is inserted at. It must
    /// follow the offset of the image before it; one inside a character is
    /// moved back to the start of the character.
    pub offset: usize,
    /// Width of the image box in CSS px.
    pub width: f32,
    /// Height of the image box in CSS px.
    pub height: f32,
}

/// Alignment along the inline axis inside the given inline size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandaloneAlign {
    /// The inline-start edge (left in left-to-right text).
    Start,
    /// The inline-end edge.
    End,
    /// The left edge.
    Left,
    /// The right edge.
    Right,
    /// Centred in the inline extent.
    Center,
    /// Justified; the last line is aligned to the start.
    Justify,
}

/// Natural glyph advances for one horizontal, single-line cell.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StandaloneCell {
    /// Static face in the document's font collection.
    pub font: crate::FontId,
    /// Resolved size of the face in CSS pixels.
    pub font_size: f32,
    /// Total inline advance in CSS pixels.
    pub advance: f32,
    /// Glyphs in drawing order, with byte ranges relative to this cell.
    pub glyphs: Vec<crate::Glyph>,
    /// Glyph indices where an additional shaped run begins within the cell.
    pub run_starts: Vec<usize>,
}

/// Lines of one shaped run.
#[derive(Debug)]
pub struct StandaloneText {
    lines: Vec<Line>,
    /// Per line, how far content moves along the logical inline axis when blanks
    /// hang instead of being aligned.
    hang_shifts: Vec<f32>,
    inline_size: f32,
    advance: f32,
    block_size: f32,
    writing_mode: WritingMode,
    container: PhysicalSize,
    /// Where each image sits in the text it was shaped with, in order.
    image_offsets: Vec<usize>,
}

/// What shodo puts in the processed text of a paragraph for each atomic
/// inline.
const OBJECT_REPLACEMENT_LEN: usize = '\u{FFFC}'.len_utf8();

impl StandaloneText {
    /// The lines in order; glyph origins are line-local logical coordinates.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// How far the content of line `index` must move in the inline direction
    /// to be aligned without its trailing blanks.
    ///
    /// shodo keeps the trailing blanks that fit on the last line and before a
    /// forced break inside the aligned content; these blanks hang outside the
    /// aligned content instead, or a right-aligned or centred `"ab "` would
    /// sit (half) a space too far to the left.
    pub fn hang_shift(&self, index: usize) -> f32 {
        self.hang_shifts.get(index).copied().unwrap_or(0.0)
    }

    /// Longest line without trailing blanks (space, tab, U+00A0).
    pub fn inline_size(&self) -> f32 {
        self.inline_size
    }

    /// Sum of line block advances.
    pub fn block_size(&self) -> f32 {
        self.block_size
    }

    /// Physical content width, excluding inline trailing blanks.
    pub fn width(&self) -> f32 {
        if self.writing_mode.is_vertical() {
            self.block_size
        } else {
            self.inline_size
        }
    }

    /// Physical layout container, including the supplied inline constraint.
    pub fn container(&self) -> PhysicalSize {
        self.container
    }

    /// First line including hanging trailing spaces.
    pub fn advance(&self) -> f32 {
        self.advance
    }

    /// Physical content height, excluding inline trailing blanks.
    pub fn height(&self) -> f32 {
        if self.writing_mode.is_vertical() {
            self.inline_size
        } else {
            self.block_size
        }
    }

    /// The offset in the text the run was shaped with of the place at
    /// `processed` in the text of the lines, which holds an object replacement
    /// character for each image that the shaped text does not. One the text
    /// itself holds is not an image and keeps its place.
    pub(crate) fn text_offset(&self, processed: usize) -> usize {
        let images = self
            .image_offsets
            .iter()
            .enumerate()
            .take_while(|&(index, &at)| at + index * OBJECT_REPLACEMENT_LEN < processed)
            .count();
        processed - images * OBJECT_REPLACEMENT_LEN
    }

    /// The border box of each image of the run, as its index in the list the
    /// run was shaped with and its place relative to the origin of the run.
    /// An image that was not placed, because the run broke off before it, is
    /// left out.
    pub fn images(&self) -> Vec<(usize, PaintRect)> {
        let mut out = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let converter =
                PhysicalConverter::new(line.writing_mode(), line.used_direction(), self.container);
            let shift = self.hang_shift(index);
            for fragment in line.fragments() {
                let Fragment::Atomic(atomic) = fragment else {
                    continue;
                };
                let mut logical = atomic.border_rect;
                logical.inline_start += shift;
                logical.block_start += line.block_offset();
                let rect = converter.rect(logical);
                out.push((
                    atomic.node.0 as usize,
                    PaintRect::new(rect.x, rect.y, rect.width, rect.height),
                ));
            }
        }
        out
    }
}

/// How many shaped runs a [`StandaloneMemo`] keeps.
const MEMO_CAPACITY: usize = 64;

/// The longest text, in bytes, a [`StandaloneMemo`] keeps a run of. The runs
/// it is for are headers and footers; a longer text that is new on every page
/// would pin as many copies of it and of its shaped lines as the memo holds
/// runs, which is the document's own memory many times over.
const MEMO_MAX_TEXT_BYTES: usize = 4096;

/// The longest `font-family` list a [`StandaloneMemo`] keeps a run of, since
/// each remembered run holds a copy of the list.
const MEMO_MAX_FAMILIES: usize = 32;

/// The most images a [`StandaloneMemo`] keeps a run of, since each remembered
/// run holds a copy of the list.
const MEMO_MAX_IMAGES: usize = 32;

/// The most lines a [`StandaloneMemo`] keeps a run of: a text of up to
/// [`MEMO_MAX_TEXT_BYTES`] that is broken at every opportunity (a width probe
/// of a narrow box) has a line for almost every character.
const MEMO_MAX_LINES: usize = 32;

/// Whether a run of `text` with `images` in `style` is small enough to be
/// remembered.
fn is_remembered(text: &str, images: &[StandaloneImage], style: &StandaloneStyle) -> bool {
    text.len() <= MEMO_MAX_TEXT_BYTES
        && images.len() <= MEMO_MAX_IMAGES
        && style.families.len() <= MEMO_MAX_FAMILIES
}

/// What tells one image of a run from another: where it sits and the bits of
/// its size, which stand in for the `f32`s, as they have no equality that
/// holds for every value.
type ImageKey = (usize, u32, u32);

fn image_key(image: &StandaloneImage) -> ImageKey {
    (image.offset, image.width.to_bits(), image.height.to_bits())
}

/// Runs shaped by [`Document::shape_standalone_text_shared`], the least
/// recently used first.
///
/// The text that repeats on every page (a running header) is looked up again
/// on each page, so it stays at the recent end, while text that is new on
/// each page (a page number) is the first to be evicted.
#[derive(Default)]
pub(crate) struct StandaloneMemo {
    state: Mutex<MemoState>,
}

#[derive(Default)]
struct MemoState {
    /// The font generations every entry was shaped under.
    generations: Option<(u64, Option<u64>)>,
    entries: Vec<MemoEntry>,
}

struct MemoEntry {
    text: String,
    images: Vec<ImageKey>,
    style: StandaloneStyle,
    // The bits stand in for the `f32`, which has no equality that holds for
    // every value.
    width: Option<u32>,
    align: StandaloneAlign,
    shaped: Arc<StandaloneText>,
}

/// What a run is looked up by.
#[derive(Clone, Copy)]
struct RunKey<'a> {
    text: &'a str,
    images: &'a [StandaloneImage],
    style: &'a StandaloneStyle,
    width: Option<f32>,
    align: StandaloneAlign,
}

impl MemoEntry {
    fn matches(&self, key: RunKey<'_>) -> bool {
        self.align == key.align
            && self.width == key.width.map(f32::to_bits)
            && self.text == key.text
            && self
                .images
                .iter()
                .copied()
                .eq(key.images.iter().map(image_key))
            && self.style == *key.style
    }
}

impl StandaloneMemo {
    /// The state for the fonts at `generations`: runs shaped under other
    /// fonts are dropped first.
    fn state(&self, generations: (u64, Option<u64>)) -> std::sync::MutexGuard<'_, MemoState> {
        // An entry is complete before it is pushed, so a panic elsewhere
        // leaves the list usable.
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.generations != Some(generations) {
            state.entries.clear();
            state.generations = Some(generations);
        }
        state
    }

    fn get(&self, generations: (u64, Option<u64>), key: RunKey<'_>) -> Option<Arc<StandaloneText>> {
        let mut state = self.state(generations);
        let index = state.entries.iter().rposition(|entry| entry.matches(key))?;
        let entry = state.entries.remove(index);
        let shaped = Arc::clone(&entry.shaped);
        state.entries.push(entry);
        Some(shaped)
    }

    fn insert(
        &self,
        generations: (u64, Option<u64>),
        key: RunKey<'_>,
        shaped: &Arc<StandaloneText>,
    ) {
        let mut state = self.state(generations);
        // Another thread may have shaped the same run in the meantime.
        state.entries.retain(|entry| !entry.matches(key));
        if state.entries.len() >= MEMO_CAPACITY {
            state.entries.remove(0);
        }
        state.entries.push(MemoEntry {
            text: key.text.to_owned(),
            images: key.images.iter().map(image_key).collect(),
            style: key.style.clone(),
            width: key.width.map(f32::to_bits),
            align: key.align,
            shaped: Arc::clone(shaped),
        });
    }
}

fn align_of(align: StandaloneAlign) -> TextAlign {
    match align {
        StandaloneAlign::Start => TextAlign::Start,
        StandaloneAlign::End => TextAlign::End,
        StandaloneAlign::Left => TextAlign::Left,
        StandaloneAlign::Right => TextAlign::Right,
        StandaloneAlign::Center => TextAlign::Center,
        StandaloneAlign::Justify => TextAlign::Justify,
    }
}

/// Where each of `images` is inserted into `text`: the offset kept at or after
/// the image before it, inside the text, and at the start of a character.
fn image_offsets(text: &str, images: &[StandaloneImage]) -> Vec<usize> {
    let mut start = 0;
    images
        .iter()
        .map(|image| {
            let mut at = image.offset.clamp(start, text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            start = at.max(start);
            start
        })
        .collect()
}

/// `text` with the blanks (space, tab, U+00A0) removed from the end of every
/// line, which [`StandaloneText::width`] leaves out, and `images` moved to the
/// same places in the shorter text. Blanks in front of an image are not at the
/// end of its line, so they stay.
fn without_trailing_blanks(
    text: &str,
    images: &[StandaloneImage],
) -> (String, Vec<StandaloneImage>) {
    let at = image_offsets(text, images);
    let mut stripped = String::with_capacity(text.len());
    let mut moved = images.to_vec();
    let mut next = 0;
    let mut line_start = 0;
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            stripped.push('\n');
        }
        let line_end = line_start + line.len();
        let out_start = stripped.len();
        // The images sit in order, so those on this line come next in the list.
        let on_line = at[next..]
            .iter()
            .take_while(|&&offset| offset <= line_end)
            .count();
        let kept_end = match on_line {
            0 => line_start,
            n => at[next + n - 1],
        };
        stripped.push_str(&text[line_start..kept_end]);
        stripped.push_str(text[kept_end..line_end].trim_end_matches([' ', '\t', '\u{a0}']));
        for slot in next..next + on_line {
            moved[slot].offset = out_start + (at[slot] - line_start);
        }
        next += on_line;
        line_start = line_end + 1;
    }
    (stripped, moved)
}

/// Break `text` into lines with the document's engine and fonts.
/// A built paragraph of one standalone run, ready to break at any width.
struct Shaped {
    paragraph: Paragraph,
    // The layout context is per run: the document's shared one needs `&mut`.
    cx: LayoutContext,
    /// The sizes of the images of the run, by their index in the image list.
    atomics: AtomicSizes,
}

impl Shaped {
    fn build(
        fonts: &FontCollection,
        limits: &Limits,
        text: &str,
        images: &[StandaloneImage],
        style: &StandaloneStyle,
    ) -> Option<Self> {
        let inline = InlineStyle {
            font_families: style.families.iter().filter_map(map_font_family).collect(),
            font_size: style.font_size,
            direction: style.direction,
            text_orientation: style.text_orientation,
            line_height: style.line_height,
            white_space_collapse: WhiteSpaceCollapse::Preserve,
            text_wrap_mode: TextWrapMode::Wrap,
            ..InlineStyle::default()
        };
        let paragraph_style = ParagraphStyle {
            root: inline.clone(),
            writing_mode: style.writing_mode,
            direction: style.direction,
            ..ParagraphStyle::default()
        };
        if images.is_empty() {
            return Self::from_run(fonts, limits, text, &inline, &paragraph_style);
        }
        let mut cx = LayoutContext::new();
        // Text between images goes in as spans of their own, numbered after
        // the images, whose ids are their positions in the list.
        let mut builder = ParagraphBuilder::new(&paragraph_style, limits);
        builder.with_line_break_override(super::atomic_breaks::around_atomics);
        let mut atomics = AtomicSizes::new();
        let horizontal = style.writing_mode == WritingMode::HorizontalTb;
        let mut spans = images.len() as u64;
        let mut push_span = |builder: &mut ParagraphBuilder, start: usize, end: usize| {
            if end > start {
                let node = NodeId(spans);
                spans += 1;
                let offset = u32::try_from(start).unwrap_or(u32::MAX);
                builder
                    .open_inline(node, &inline, InlineEdges::default())
                    .push_text(TextSource::Dom { node, offset }, &text[start..end])
                    .close_inline();
            }
        };
        // A size that is not a length is no size at all.
        let usable = |length: f32| {
            if length.is_finite() {
                length.max(0.0)
            } else {
                0.0
            }
        };
        let mut start = 0;
        for (index, (image, at)) in images.iter().zip(image_offsets(text, images)).enumerate() {
            push_span(&mut builder, start, at);
            start = at;
            let node = NodeId(index as u64);
            builder.push_atomic(node, &inline, InlineEdges::default());
            // The baseline of an image is its bottom margin edge.
            let (width, height) = (usable(image.width), usable(image.height));
            atomics.insert(
                node,
                AtomicSize {
                    inline_size: if horizontal { width } else { height },
                    block_size: if horizontal { height } else { width },
                    ..AtomicSize::default()
                },
            );
        }
        push_span(&mut builder, start, text.len());
        let paragraph = builder.build(&mut cx, fonts).ok()?;
        Some(Self {
            paragraph,
            cx,
            atomics,
        })
    }

    /// `text` shaped as one run in `inline`.
    fn from_run(
        fonts: &FontCollection,
        limits: &Limits,
        text: &str,
        inline: &InlineStyle,
        paragraph_style: &ParagraphStyle,
    ) -> Option<Self> {
        let mut cx = LayoutContext::new();
        let paragraph = RichText::with_limits(paragraph_style, limits)
            .push(text, inline)
            .build(&mut cx, fonts)
            .ok()?;
        Some(Self {
            paragraph,
            cx,
            atomics: AtomicSizes::new(),
        })
    }

    // Break the column once. Each source cell must account for exactly one
    // complete line, with one unambiguous UTF-8 scalar per painted glyph.
    fn cells_from_lines(&mut self, text: &str, width: f32) -> Option<Vec<StandaloneCell>> {
        if self.paragraph.text() != text || text.chars().any(|c| c.is_control() && c != '\n') {
            return None;
        }
        let lines = self.lines(Some(width), StandaloneAlign::Start);
        let mut cells = Vec::with_capacity(lines.len());
        let mut base = 0;
        let mut sources = text.split('\n');
        for line in lines {
            let source = sources.next()?;
            if source.is_empty() || source.trim() != source || line.inline_size() > width {
                return None;
            }
            let mut metrics = None;
            let mut glyphs = Vec::new();
            let mut run_starts = Vec::new();
            let mut pen = 0.;
            let mut chars = source.char_indices();
            for fragment in line.fragments() {
                // The paragraph contains plain text only, with no atomic or ruby nodes.
                let Fragment::GlyphRun(run) = fragment else {
                    continue;
                };
                let face = run.font_data()?;
                let id = crate::FontId::from_blob_index(face.data.into_raw_parts().1, face.index);
                let current = (id, run.font_size(), run.baseline());
                if run.bidi_level() != 0
                    || run.embolden()
                    || run.skew().is_some()
                    || !run.normalized_coords().is_empty()
                    || !run.variations().is_empty()
                    || metrics
                        .replace(current)
                        .is_some_and(|first| first != current)
                {
                    return None;
                }
                if !glyphs.is_empty() {
                    run_starts.push(glyphs.len());
                }
                for (i, g) in run.glyphs().enumerate() {
                    let (offset, c) = chars.next()?;
                    if g.id == 0 || g.cluster as usize != base + offset {
                        return None;
                    }
                    let (x, y) = run.glyph_origin(i)?;
                    glyphs.push(crate::Glyph {
                        id: g.id,
                        advance: g.advance,
                        x_offset: x - pen,
                        y_offset: y - run.baseline(),
                        text_range: offset..offset + c.len_utf8(),
                    });
                    pen += g.advance;
                }
            }
            if chars.next().is_some() {
                return None;
            }
            let (font, font_size, _) = metrics?;
            cells.push(StandaloneCell {
                font,
                font_size,
                advance: line.inline_size(),
                glyphs,
                run_starts,
            });
            base += source.len() + 1;
        }
        sources.next().is_none().then_some(cells)
    }

    fn lines(&mut self, width: Option<f32>, align: StandaloneAlign) -> Vec<Line> {
        let options = LineOptions {
            text_align: align_of(align),
            ..LineOptions::default()
        };
        self.paragraph.break_all(
            &mut self.cx,
            &options,
            width.unwrap_or(UNBOUNDED_WIDTH),
            &self.atomics,
        )
    }
}

/// The advance of `text` laid out alone in `inline`, the style of a run of a
/// paragraph that runs in `writing_mode`, with its blanks kept, and the
/// ascent of the first font the style selects, as a distance. The ascent is
/// the font's own, over its alphabetic baseline, in a vertical paragraph as
/// well. `None` when the text does not lay out.
pub(crate) fn measure_run(
    fonts: &FontCollection,
    inline: &InlineStyle,
    writing_mode: WritingMode,
    text: &str,
) -> Option<(f32, f32)> {
    let (advance, ascent) = measure_run_in(fonts, inline, writing_mode, text)?;
    if writing_mode == WritingMode::HorizontalTb {
        return Some((advance, ascent));
    }
    let (_, ascent) = measure_run_in(fonts, inline, WritingMode::HorizontalTb, text)?;
    Some((advance, ascent))
}

/// [`measure_run`] with the ascent measured on the lines of `writing_mode`.
fn measure_run_in(
    fonts: &FontCollection,
    inline: &InlineStyle,
    writing_mode: WritingMode,
    text: &str,
) -> Option<(f32, f32)> {
    // Alone, a trailing blank would end the paragraph and could collapse;
    // in the paragraph it is followed by the item's content.
    let inline = InlineStyle {
        white_space_collapse: WhiteSpaceCollapse::Preserve,
        ..inline.clone()
    };
    let paragraph_style = ParagraphStyle {
        root: inline.clone(),
        writing_mode,
        direction: inline.direction,
        ..ParagraphStyle::default()
    };
    let mut shaped = Shaped::from_run(fonts, &Limits::default(), text, &inline, &paragraph_style)?;
    let lines = shaped.lines(None, StandaloneAlign::Start);
    let line = lines.first()?;
    let metrics = line.metrics();
    Some((
        advance_of(line),
        (metrics.text_over - metrics.baseline).abs(),
    ))
}

/// How far above its baseline a line made of `text` in `inline` alone
/// reaches, with the style's own `line-height`: the room an inline box of that
/// text takes above the baseline of a line (CSS 2, 10.8.1). The first
/// available font sets it, as for a line's strut, together with the fonts the
/// glyphs of `text` fall back to. `None` when nothing lays out.
pub(crate) fn line_ascent(
    fonts: &FontCollection,
    limits: &Limits,
    text: &str,
    inline: &InlineStyle,
) -> Option<f32> {
    let inline = InlineStyle {
        white_space_collapse: WhiteSpaceCollapse::Preserve,
        ..inline.clone()
    };
    let paragraph_style = ParagraphStyle {
        root: inline.clone(),
        writing_mode: WritingMode::HorizontalTb,
        direction: inline.direction,
        ..ParagraphStyle::default()
    };
    let mut shaped = Shaped::from_run(fonts, limits, text, &inline, &paragraph_style)?;
    let lines = shaped.lines(None, StandaloneAlign::Start);
    let line = lines.first()?;
    Some(line.baseline(shodo::geometry::BaselineKind::Alphabetic) - line.block_start_leading())
}

/// The advance of `line` with its trailing blanks, whether shodo keeps them
/// in the line or lets them hang.
fn advance_of(line: &Line) -> f32 {
    line.inline_size() + line.hang_end()
}

/// The inline constraint of a standalone run.
#[derive(Clone, Copy)]
enum StandaloneWidth {
    /// A caller-supplied constraint, or none.
    Given(Option<f32>),
    /// The run's own unconstrained width, as if it were measured with no
    /// constraint first and then shaped again inside that width.
    Fit,
}

fn widest(lines: &[Line]) -> f32 {
    lines.iter().map(Line::inline_size).fold(0.0, f32::max)
}

impl Document {
    /// Whether [`Document::shape_standalone_text`] would take this text and
    /// size: the text is not empty and the size is usable. A shodo limit
    /// error is the one case this cannot foresee.
    #[doc(hidden)]
    pub fn standalone_text_eligible(&self, text: &str, font_size: f32) -> bool {
        !text.is_empty() && font_size.is_finite() && font_size > 0.0
    }

    /// Shape `text` with the inline engine and the document's fonts, or the
    /// installed fonts for a document that was never laid out.
    ///
    /// `width` constrains the logical inline size (physical height in vertical flow).
    /// `None` when the text is empty, the size is unusable (see
    /// [`Document::standalone_text_eligible`]), or a limit is exceeded: there
    /// is then nothing to draw.
    #[doc(hidden)]
    pub fn shape_standalone_text(
        &self,
        text: &str,
        style: &StandaloneStyle,
        width: Option<f32>,
        align: StandaloneAlign,
    ) -> Option<StandaloneText> {
        self.shape_standalone(text, &[], style, StandaloneWidth::Given(width), align)
    }

    /// [`Document::shape_standalone_text`] with `images` inserted into the
    /// text as atomic inlines that sit on the baseline of their line, which
    /// [`StandaloneText::images`] places. A run of images alone has no text.
    #[doc(hidden)]
    pub fn shape_standalone_text_with_images(
        &self,
        text: &str,
        images: &[StandaloneImage],
        style: &StandaloneStyle,
        width: Option<f32>,
        align: StandaloneAlign,
    ) -> Option<StandaloneText> {
        self.shape_standalone(text, images, style, StandaloneWidth::Given(width), align)
    }

    /// [`Document::shape_standalone_text`] for callers that shape the same
    /// run again and again, such as the margin boxes of every page: a run
    /// that was shaped recently with the same text, style, width and
    /// alignment is handed out again instead of being shaped a second time.
    ///
    /// The runs are remembered together with the document's fonts, so a
    /// document that gets another font collection shapes anew, and so does
    /// one whose collection changes under it (a font is registered, or a
    /// generic or fallback family list is set). A document that was never
    /// laid out has none to tie them to and shapes every time, and so does a
    /// text of more than 4 KiB, a list of more than 32 font families, a run of
    /// more than 32 images or a run of more than 32 lines.
    #[doc(hidden)]
    pub fn shape_standalone_text_shared(
        &self,
        text: &str,
        style: &StandaloneStyle,
        width: Option<f32>,
        align: StandaloneAlign,
    ) -> Option<Arc<StandaloneText>> {
        self.shape_standalone_text_shared_with_images(text, &[], style, width, align)
    }

    /// [`Document::shape_standalone_text_shared`] with `images` inserted as
    /// [`Document::shape_standalone_text_with_images`] does. The images are part
    /// of what a remembered run is looked up by: their places and sizes.
    #[doc(hidden)]
    pub fn shape_standalone_text_shared_with_images(
        &self,
        text: &str,
        images: &[StandaloneImage],
        style: &StandaloneStyle,
        width: Option<f32>,
        align: StandaloneAlign,
    ) -> Option<Arc<StandaloneText>> {
        let remembered = self
            .ifc
            .as_ref()
            .filter(|_| is_remembered(text, images, style));
        let Some(state) = remembered else {
            return self
                .shape_standalone_text_with_images(text, images, style, width, align)
                .map(Arc::new);
        };
        // Read before shaping: a change of the fonts while this run is shaped
        // then drops the run again at the next look-up.
        let generations = state.fonts.generations();
        let key = RunKey {
            text,
            images,
            style,
            width,
            align,
        };
        if let Some(shaped) = state.standalone_memo.get(generations, key) {
            return Some(shaped);
        }
        let shaped =
            Arc::new(self.shape_standalone_text_with_images(text, images, style, width, align)?);
        if shaped.lines().len() <= MEMO_MAX_LINES {
            state.standalone_memo.insert(generations, key, &shaped);
        }
        Some(shaped)
    }

    /// Shape `text` inside its own unconstrained width.
    ///
    /// The result is the one [`Document::shape_standalone_text`] gives with
    /// `width` set to the [`StandaloneText::width`] of an unconstrained run,
    /// but the text is shaped once instead of twice.
    #[doc(hidden)]
    pub fn shape_standalone_text_fitted(
        &self,
        text: &str,
        style: &StandaloneStyle,
        align: StandaloneAlign,
    ) -> Option<StandaloneText> {
        self.shape_standalone(text, &[], style, StandaloneWidth::Fit, align)
    }

    /// Shape newline-separated cells with the same standalone style and content width.
    ///
    /// Each newline separates two cells. Callers must supply the cell boundaries
    /// and ensure the style describes all shaping properties of the source text.
    /// Use ordinary layout for inline markup, custom spacing, or other properties
    /// that cannot be represented by the standalone style.
    ///
    /// Returns one result per cell in input order, or no results if any cell
    /// needs ordinary layout. Cells must fit one horizontal line in a single
    /// static face with one glyph per Unicode scalar. The caller supplies the baseline,
    /// alignment and paint. An installed document font collection is required.
    #[doc(hidden)]
    pub fn shape_standalone_cells(
        &self,
        text: &str,
        style: &StandaloneStyle,
        width: f32,
    ) -> Option<Vec<StandaloneCell>> {
        let cells = self.shape_standalone_cell_runs(text, style, width)?;
        cells
            .iter()
            .all(|cell| cell.run_starts.is_empty())
            .then_some(cells)
    }

    /// Shape single-line cells, including script changes within a single face.
    ///
    /// Like [`Self::shape_standalone_cells`], but callers must preserve the
    /// boundaries in [`StandaloneCell::run_starts`] when emitting text. Glyph
    /// positions and byte ranges are relative to the cell, not each run.
    #[doc(hidden)]
    pub fn shape_standalone_cell_runs(
        &self,
        text: &str,
        style: &StandaloneStyle,
        width: f32,
    ) -> Option<Vec<StandaloneCell>> {
        if !self.standalone_text_eligible(text, style.font_size)
            || style.writing_mode != WritingMode::HorizontalTb
            || style.direction != Direction::Ltr
            || !width.is_finite()
            || width < 0.0
        {
            return None;
        }
        let state = self.ifc.as_ref()?;
        let mut shaped = Shaped::build(&state.fonts, &state.limits, text, &[], style)?;
        let Some(cells) = shaped.paragraph.direct_cells(text, width) else {
            return shaped.cells_from_lines(text, width);
        };
        Some(
            cells
                .into_iter()
                .map(|cell| {
                    let index = cell.font.index;
                    let (_, blob) = cell.font.data.into_raw_parts();
                    StandaloneCell {
                        font: crate::FontId::from_blob_index(blob, index),
                        font_size: cell.font_size,
                        advance: cell.advance,
                        run_starts: Vec::new(),
                        glyphs: cell
                            .glyphs
                            .into_iter()
                            .enumerate()
                            .map(|(offset, glyph)| crate::Glyph {
                                id: glyph.id,
                                advance: glyph.advance,
                                x_offset: 0.0,
                                y_offset: 0.0,
                                text_range: offset..offset + 1,
                            })
                            .collect(),
                    }
                })
                .collect(),
        )
    }

    fn shape_standalone(
        &self,
        text: &str,
        images: &[StandaloneImage],
        style: &StandaloneStyle,
        width: StandaloneWidth,
        align: StandaloneAlign,
    ) -> Option<StandaloneText> {
        // Images give a run something to lay out when there is no text.
        let images_alone = text.is_empty()
            && !images.is_empty()
            && style.font_size.is_finite()
            && style.font_size > 0.0;
        if !self.standalone_text_eligible(text, style.font_size) && !images_alone {
            return None;
        }
        let installed;
        let (fonts, limits) = match &self.ifc {
            Some(state) => (&state.fonts, &state.limits),
            None => {
                installed = (crate::fonts::system_font_collection(), Limits::default());
                (&installed.0, &installed.1)
            }
        };
        let mut shaped = Shaped::build(fonts, limits, text, images, style)?;
        // shodo keeps the trailing spaces that fit on the last line and before
        // a forced break inside `inline_size`; the width leaves them out. The
        // width and the alignment shift therefore use a copy without trailing
        // blanks, whose images stay at the same places in the text.
        let (stripped, ink_images) = without_trailing_blanks(text, images);
        let mut ink = if stripped == text || (stripped.is_empty() && ink_images.is_empty()) {
            None
        } else {
            Some(Shaped::build(fonts, limits, &stripped, &ink_images, style)?)
        };
        let width = match width {
            StandaloneWidth::Given(width) => width,
            StandaloneWidth::Fit => {
                let measured = match &mut ink {
                    Some(ink) => widest(&ink.lines(None, align)),
                    None if stripped == text => widest(&shaped.lines(None, align)),
                    None => 0.0,
                };
                let measured = measured.max(0.0);
                Some(if style.writing_mode.is_vertical() {
                    shaped.lines(None, align).iter().map(Line::block_size).sum()
                } else {
                    measured
                })
            }
        };
        let lines = shaped.lines(width, align);
        let ink_lines = if stripped == text {
            None
        } else {
            Some(
                ink.as_mut()
                    .map_or_else(Vec::new, |ink| ink.lines(width, align)),
            )
        };
        let line_width = widest(ink_lines.as_deref().unwrap_or(&lines));
        // Start-like alignments put the content at the same place with or
        // without its trailing blanks; the copy's lines pair with the text's
        // lines by index (stripping only shortens line ends).
        let rtl = lines
            .first()
            .is_some_and(|line| line.used_direction() == Direction::Rtl);
        let factor = match align {
            StandaloneAlign::End => 1.0,
            StandaloneAlign::Right if !rtl => 1.0,
            StandaloneAlign::Left if rtl => 1.0,
            StandaloneAlign::Center => 0.5,
            _ => 0.0,
        };
        let hang_shifts = match &ink_lines {
            Some(ink) if factor > 0.0 => lines
                .iter()
                .zip(ink.iter().map(Some).chain(std::iter::repeat(None)))
                .map(|(line, ink)| {
                    let ink_size = ink.map_or(0.0, Line::inline_size);
                    (factor * (line.inline_size() - ink_size)).max(0.0)
                })
                .collect(),
            _ => Vec::new(),
        };
        // `inline_size + hang_end` does not change when shodo retains a space.
        let advance = lines.first().map_or(line_width, advance_of);
        let block_size = lines.iter().map(Line::block_size).sum();
        let inline_extent = width.unwrap_or(line_width).max(0.0);
        let container = if style.writing_mode.is_vertical() {
            PhysicalSize {
                width: block_size,
                height: inline_extent,
            }
        } else {
            PhysicalSize {
                width: inline_extent,
                height: block_size,
            }
        };
        if let Some(state) = &self.ifc {
            state.standalone_calls.fetch_add(1, Ordering::Relaxed);
        }
        Some(StandaloneText {
            lines,
            hang_shifts,
            inline_size: line_width.max(0.0),
            advance: advance.max(0.0),
            block_size,
            writing_mode: style.writing_mode,
            container,
            image_offsets: image_offsets(text, images),
        })
    }

    /// How many times [`Document::shape_standalone_text`] produced a result.
    #[doc(hidden)]
    pub fn standalone_text_calls(&self) -> usize {
        self.ifc
            .as_ref()
            .map_or(0, |state| state.standalone_calls.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests;
