//! Size and place an initial letter (CSS Inline 3 §7): a `::first-letter`
//! with `initial-letter` is laid out as a float at the start of its
//! paragraph, sized so that it spans its lines from the cap height of the
//! first one to the baseline of the last.

use raikiri_style::ComputedValues;
use raikiri_style::property::{
    CalcLengthPercentage, ComputedLengthMath, Direction, FloatValue, TextTransform, WritingMode,
};
use raikiri_style::resolve::{
    ComputedLength, ComputedLengthPercentageOrAuto, ComputedLengthPercentageOrCalc,
    ComputedLineHeight, ComputedPadding,
};
use shodo::font::FontCollection;
use std::sync::Arc;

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
    /// How much less room the letter's box takes below its baseline than
    /// its descent: the box ends at the bottom of the letter's ink (CSS
    /// Inline 3 §7.5.5).
    pub(crate) descent_trim: f32,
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
    // The paragraph's lines are measured in its first available font.
    let (root_metrics, _) = super::ch::text_font_metrics(fonts, root, " ", root.font_size.0)?;
    let line = line_height(root, &root_metrics);
    // The letter's cap height spans `size` lines, from the cap height of the
    // first to the baseline of the last (CSS Inline 3 §7.3).
    let cap = (size - 1.0) * line + root_metrics.cap_height;
    // The letter is measured as it is drawn, after `text-transform`.
    let text = match letter.text_transform {
        TextTransform::Uppercase | TextTransform::Capitalize => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        _ => text.to_owned(),
    };
    // The letter's metrics for each px of its font size, read at a size
    // large enough that their rounding does not matter, in the instance
    // that automatic optical sizing picks for `optical_size`, and the font
    // size that makes its cap height span the lines.
    const REFERENCE: f32 = 1000.0;
    let mut reference = letter.clone();
    reference.font_size = ComputedLength(REFERENCE);
    // The letter is sized in the face that draws its letter; punctuation
    // around it may fall back to other faces, each of which draws its own
    // marks.
    let (before, letter_text, after) = split_punctuation(&text);
    let measure = |optical_size: f32| {
        let (metrics, letter_ink) =
            super::ch::text_font_metrics(fonts, &reference, letter_text, optical_size)?;
        let ink_descent = before
            .chars()
            .chain(after.chars())
            .filter_map(|mark| {
                let mut encoded = [0; 4];
                let mark = mark.encode_utf8(&mut encoded);
                super::ch::text_font_metrics(fonts, &reference, mark, optical_size)?.1
            })
            .chain(letter_ink)
            .reduce(f32::max);
        let unit_metrics = shodo::font::FontMetrics {
            ascent: metrics.ascent / REFERENCE,
            descent: metrics.descent / REFERENCE,
            cap_height: metrics.cap_height / REFERENCE,
            ..metrics
        };
        (unit_metrics.cap_height > 0.0).then_some(())?;
        let ink_descent = ink_descent.unwrap_or(metrics.descent) / REFERENCE;
        Some((unit_metrics, ink_descent, cap / unit_metrics.cap_height))
    };
    // The optical size is the size the letter is drawn at, which depends on
    // the instance's cap height: measured once at the letter's own size,
    // then again at the size that gives.
    let (_, _, first_size) = measure(letter.font_size.0)?;
    let (unit_metrics, ink_descent, font_size) = measure(first_size)?;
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
    // A letter that sinks more lines than its size still starts at the
    // first line (CSS Inline 3 §7.6.1).
    let cap_top = first_cap;
    Some(InitialLetter {
        font_size,
        line_height: ascent + descent,
        top: cap_top - (ascent - unit_metrics.cap_height * font_size) - shift,
        central_top: (size * line - ascent - descent) / 2.0 - shift,
        first_baseline: (shift > 0.0).then_some(half_leading + root_metrics.ascent + shift),
        descent_trim: descent - ink_descent * font_size,
    })
}

impl InitialLetter {
    /// Give `styles`, those of the letter's boxes from the outermost in, the
    /// size and place of the initial letter: the letter's font size and line
    /// height for every box, so that none of them makes its line taller, and
    /// for the innermost, the float's offset along the block axis.
    pub(crate) fn apply(&self, styles: &mut [&mut ComputedValues]) {
        for cv in styles.iter_mut() {
            cv.font_size = ComputedLength(self.font_size);
            cv.line_height = ComputedLineHeight::Length(ComputedLength(self.line_height));
        }
        let Some(cv) = styles.last_mut() else {
            return;
        };
        // The letter moves along the block axis, from the side its lines
        // start on. Its border and padding there widen the room it takes
        // without moving its glyph (CSS Inline 3, initial letters' margins,
        // borders and padding), so the margin takes them back.
        let (margin, padding, border) = (&mut cv.margin, &cv.padding, &cv.border);
        let (start, offset, padding, border) = match cv.cssom_writing_mode {
            WritingMode::VerticalRl => (
                &mut margin.right,
                self.central_top,
                &padding.right,
                &border.right,
            ),
            WritingMode::VerticalLr => (
                &mut margin.left,
                self.central_top,
                &padding.left,
                &border.left,
            ),
            WritingMode::SidewaysRl => (&mut margin.right, self.top, &padding.right, &border.right),
            WritingMode::SidewaysLr => (&mut margin.left, self.top, &padding.left, &border.left),
            _ => (&mut margin.top, self.top, &padding.top, &border.top),
        };
        let moved = offset_margin(start, length(offset - border.width().px()));
        *start = match padding {
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(px)) => {
                offset_margin(&moved, length(-px))
            }
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Percent(percent)) => {
                offset_margin(
                    &moved,
                    CalcLengthPercentage {
                        percent: -percent,
                        px: 0.0,
                    },
                )
            }
            // A `calc()` or a comparison may come out negative, which leaves
            // no padding, so it is taken back as an expression held at zero
            // that keeps its percentage basis until layout.
            ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Calc(calc)) => {
                take_back(&moved, &ComputedLengthMath::from_length(*calc))
            }
            ComputedPadding::Math(padding) => take_back(&moved, padding),
        };
        // Its box ends at the bottom of its ink, on the block-end side
        // where its glyph faces down. A `vertical-lr` letter turns its
        // descent to the block start, where its box is not trimmed.
        let end = match cv.cssom_writing_mode {
            WritingMode::VerticalRl | WritingMode::SidewaysRl => Some(&mut margin.left),
            WritingMode::VerticalLr => None,
            WritingMode::SidewaysLr => Some(&mut margin.right),
            _ => Some(&mut margin.bottom),
        };
        if let Some(end) = end {
            *end = offset_margin(end, length(-self.descent_trim));
        }
    }
}

/// Float `cv`, the style of an initial letter, at the inline start of its
/// paragraph (CSS Inline 3 §7.6), whose direction is `direction`: the
/// letter's own direction, which it may inherit from an element inside the
/// paragraph, only orders its text.
pub(crate) fn float_at_start(cv: &mut ComputedValues, direction: Direction) {
    cv.float = if direction == Direction::Rtl {
        FloatValue::Right
    } else {
        FloatValue::Left
    };
}

/// `text`, the text of a `::first-letter`, split into the punctuation and
/// spaces before its letter, the letter, and those after it.
fn split_punctuation(text: &str) -> (&str, &str, &str) {
    use icu_properties::CodePointMapData;
    use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};
    let categories = CodePointMapData::<GeneralCategory>::new();
    let mark = |ch: char| {
        ch.is_whitespace()
            || GeneralCategoryGroup::Punctuation.contains(categories.get(ch))
            || GeneralCategoryGroup::Separator.contains(categories.get(ch))
    };
    let letter = text.trim_start_matches(mark);
    let before = &text[..text.len() - letter.len()];
    let trimmed = letter.trim_end_matches(mark);
    (before, trimmed, &letter[trimmed.len()..])
}

/// The length `px` with no percentage.
fn length(px: f32) -> CalcLengthPercentage {
    CalcLengthPercentage { percent: 0.0, px }
}

/// The margin `margin` less the used value of the padding `padding`, which
/// is never negative.
fn take_back(
    margin: &ComputedLengthPercentageOrAuto,
    padding: &ComputedLengthMath,
) -> ComputedLengthPercentageOrAuto {
    ComputedLengthPercentageOrAuto::Math(margin_math(margin).minus(&padding.non_negative()))
}

/// The margin `margin` as a length and a percentage, when it is linear. An
/// `auto` margin of a float is zero.
fn margin_length(margin: &ComputedLengthPercentageOrAuto) -> CalcLengthPercentage {
    match margin {
        ComputedLengthPercentageOrAuto::Px(px) => length(*px),
        ComputedLengthPercentageOrAuto::Percent(percent) => CalcLengthPercentage {
            percent: *percent,
            px: 0.0,
        },
        ComputedLengthPercentageOrAuto::Calc(calc) => *calc,
        _ => length(0.0),
    }
}

/// The margin `margin` as a comparison expression.
fn margin_math(margin: &ComputedLengthPercentageOrAuto) -> Arc<ComputedLengthMath> {
    match margin {
        ComputedLengthPercentageOrAuto::Math(math) => Arc::clone(math),
        _ => ComputedLengthMath::from_length(margin_length(margin)),
    }
}

/// The margin `margin` moved by `offset`, keeping its percentage and any
/// comparison it holds.
fn offset_margin(
    margin: &ComputedLengthPercentageOrAuto,
    offset: CalcLengthPercentage,
) -> ComputedLengthPercentageOrAuto {
    match margin {
        ComputedLengthPercentageOrAuto::Math(math) => {
            ComputedLengthPercentageOrAuto::Math(math.offset_by(offset))
        }
        _ => {
            let base = margin_length(margin);
            let moved = CalcLengthPercentage {
                percent: base.percent + offset.percent,
                px: base.px + offset.px,
            };
            if moved.percent == 0.0 {
                ComputedLengthPercentageOrAuto::Px(moved.px)
            } else {
                ComputedLengthPercentageOrAuto::Calc(moved)
            }
        }
    }
}

#[cfg(test)]
mod tests;
