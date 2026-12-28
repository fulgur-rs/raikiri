//! Size and place an initial letter (CSS Inline 3 §7): a `::first-letter`
//! with `initial-letter` is laid out as a float at the start of its
//! paragraph, sized so that it spans its lines from the cap height of the
//! first one to the baseline of the last.

use raikiri_style::ComputedValues;
use raikiri_style::property::{Direction, FloatValue, WritingMode};
use raikiri_style::resolve::{ComputedLength, ComputedLengthPercentageOrAuto, ComputedLineHeight};
use shodo::font::FontCollection;

/// How an initial letter is sized and placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InitialLetter {
    /// The font size of the letter, in px.
    pub(crate) font_size: f32,
    /// The height of the letter's box: its ascent and descent.
    pub(crate) line_height: f32,
    /// The offset of the letter's box from where the paragraph's first line
    /// holds its content, below the room it leaves for a raised letter.
    pub(crate) top: f32,
    /// The same offset in a vertical writing mode, where the letter is
    /// centred over the lines it spans, like the central baseline that
    /// sets their glyphs.
    pub(crate) central_top: f32,
    /// The lowest the baseline of the paragraph's first line may sit: a
    /// letter that rises above its first line still starts at the
    /// paragraph's top, and the lines move down to make room for it.
    pub(crate) first_baseline: Option<f32>,
}

/// The used line height of `cv` in px, with `metrics` of its font.
fn line_height(cv: &ComputedValues, metrics: &shodo::font::FontMetrics) -> f32 {
    match cv.line_height {
        ComputedLineHeight::Length(length) => length.0,
        ComputedLineHeight::Number(number) => number * cv.font_size.0,
        _ => metrics.ascent + metrics.descent + metrics.line_gap,
    }
}

/// The initial letter `letter`, the style of `text`, makes in a paragraph
/// whose root has the style `root`, or `None` when it is no initial letter.
pub(crate) fn initial_letter(
    letter: &ComputedValues,
    root: &ComputedValues,
    text: &str,
    fonts: &FontCollection,
) -> Option<InitialLetter> {
    let (size, sink) = letter.initial_letter.used()?;
    let root_metrics = super::ch::text_font_metrics(fonts, root, text)?;
    // The letter's metrics for each px of its font size, read at a size
    // large enough that their rounding does not matter.
    const REFERENCE: f32 = 1000.0;
    let mut reference = letter.clone();
    reference.font_size = ComputedLength(REFERENCE);
    let metrics = super::ch::text_font_metrics(fonts, &reference, text)?;
    let unit_metrics = shodo::font::FontMetrics {
        ascent: metrics.ascent / REFERENCE,
        descent: metrics.descent / REFERENCE,
        cap_height: metrics.cap_height / REFERENCE,
        ..metrics
    };
    (unit_metrics.cap_height > 0.0).then_some(())?;
    let line = line_height(root, &root_metrics);
    // The letter's cap height spans `size` lines, from the cap height of the
    // first to the baseline of the last (CSS Inline 3 §7.3).
    let cap = (size - 1.0) * line + root_metrics.cap_height;
    let font_size = cap / unit_metrics.cap_height;
    let ascent = unit_metrics.ascent * font_size;
    let descent = unit_metrics.descent * font_size;
    // The cap height of the first line, from its top.
    let half_leading = (line - root_metrics.ascent - root_metrics.descent) / 2.0;
    let first_cap = half_leading + root_metrics.ascent - root_metrics.cap_height;
    // The letter's baseline sits on the baseline of line `sink` (CSS
    // Inline 3 §7.5): a letter that sinks fewer lines than its size rises
    // above the first line, and the lines move down to make room for it.
    let sink = sink as f32;
    let shift = ((size - sink) * line).max(0.0);
    let cap_top = first_cap + ((sink - size) * line).max(0.0);
    Some(InitialLetter {
        font_size,
        line_height: ascent + descent,
        top: cap_top - (ascent - unit_metrics.cap_height * font_size) - shift,
        central_top: (size * line - ascent - descent) / 2.0 + ((sink - size) * line).max(0.0)
            - shift,
        first_baseline: (shift > 0.0).then_some(half_leading + root_metrics.ascent + shift),
    })
}

impl InitialLetter {
    /// Give `cv`, the style of the letter, the size and place of the
    /// initial letter: a float at the inline start of the paragraph.
    pub(crate) fn apply(&self, cv: &mut ComputedValues) {
        cv.font_size = ComputedLength(self.font_size);
        cv.line_height = ComputedLineHeight::Length(ComputedLength(self.line_height));
        cv.float = if cv.direction == Direction::Rtl {
            FloatValue::Right
        } else {
            FloatValue::Left
        };
        // The letter moves along the block axis, from the side its lines
        // start on.
        let (side, offset) = match cv.cssom_writing_mode {
            WritingMode::VerticalRl => (&mut cv.margin.right, self.central_top),
            WritingMode::VerticalLr => (&mut cv.margin.left, self.central_top),
            WritingMode::SidewaysRl => (&mut cv.margin.right, self.top),
            WritingMode::SidewaysLr => (&mut cv.margin.left, self.top),
            _ => (&mut cv.margin.top, self.top),
        };
        let margin = match *side {
            ComputedLengthPercentageOrAuto::Px(margin) => margin,
            _ => 0.0,
        };
        *side = ComputedLengthPercentageOrAuto::Px(margin + offset);
    }
}
