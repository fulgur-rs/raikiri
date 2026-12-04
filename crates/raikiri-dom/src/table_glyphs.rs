//! Reuse of short, single-run text shaped during table column measurement.

use crate::{FontId, Glyph, PositionedGlyphRun};

// The header holds font identity, metrics, byte length, and shaping inputs.
// It is followed by the text itself and an id/advance pair per Unicode scalar.
const HEADER: usize = 46;
const MAX_TEXT: usize = 20;
const GLYPH_BYTES: usize = 8;
const MAX_RECORD: usize = HEADER + MAX_TEXT * (1 + GLYPH_BYTES);
// At this magnitude, f32 stops distinguishing every Shodo 1/64 px layout unit.
const EXACT_POSITION_LIMIT: f32 = (1 << 18) as f32;

/// Inputs that must agree when substituting measured glyphs into a sample run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TableGlyphStyle {
    letter_spacing: f32,
    word_spacing: f32,
    numeric_features: u8,
    language: [u8; 8],
}

impl TableGlyphStyle {
    pub(crate) fn from_computed(cv: &raikiri_style::ComputedValues) -> Option<Self> {
        use raikiri_style::property as p;
        // The record represents numeric features explicitly. Other OpenType
        // settings are eligible only at their initial values.
        if cv.font_feature_settings != p::FontFeatureSettings::Normal
            || cv.font_kerning != p::FontKerning::Auto
            || cv.font_variant_ligatures != p::FontVariantLigatures::Normal
            || cv.font_variant_position != p::FontVariantPosition::Normal
            || cv.font_variant_caps != p::FontVariantCaps::Normal
            || cv.font_variant_east_asian != p::FontVariantEastAsian::initial()
            || cv.font_optical_sizing != p::FontOpticalSizing::Auto
            || cv.font_language_override != p::FontLanguageOverride::Normal
            || cv.font_variation_settings != p::FontVariationSettings::Normal
            || cv.text_spacing_trim != p::TextSpacingTrim::Normal
            || cv.word_space_transform != p::WordSpaceTransform::None
        {
            return None;
        }
        let n = cv.font_variant_numeric;
        let numeric_features = u8::from(n.lining_nums)
            | (u8::from(n.oldstyle_nums) << 1)
            | (u8::from(n.proportional_nums) << 2)
            | (u8::from(n.tabular_nums) << 3)
            | (u8::from(n.diagonal_fractions) << 4)
            | (u8::from(n.stacked_fractions) << 5)
            | (u8::from(n.ordinal) << 6)
            | (u8::from(n.slashed_zero) << 7);
        let (letter_spacing, word_spacing) = crate::layout::ifc::style::used_glyph_spacing(cv);
        Some(Self {
            letter_spacing,
            word_spacing,
            numeric_features,
            language: [0; 8],
        })
    }

    pub(crate) fn with_language(mut self, language: Option<&str>) -> Option<Self> {
        if let Some(tag) = language {
            let bytes = self.language.get_mut(..tag.len())?;
            if !tag.split('-').all(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            }) {
                return None;
            }
            bytes.copy_from_slice(tag.as_bytes());
        }
        Some(self)
    }
}

fn eligible_text(text: &str) -> bool {
    (1..=MAX_TEXT).contains(&text.len())
        && text
            .chars()
            .all(|ch| matches!(ch, ' '..='~' | 'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ー' | '一'..='鿿'))
}

fn record_len(text: &str) -> usize {
    HEADER + text.len() + text.chars().count() * GLYPH_BYTES
}

pub(crate) fn capture(
    store: &dyn crate::TableGlyphRecorder,
    id: usize,
    text: &str,
    p: &shodo::Paragraph,
    options: &shodo::style::LineOptions,
    shaping: impl FnOnce() -> Option<TableGlyphStyle>,
    cx: &mut Option<shodo::LayoutContext>,
) {
    // Justification can change advances when the cell gets its final width.
    if !eligible_text(text)
        || text != p.text()
        || options.text_align == shodo::style::TextAlign::JustifyAll
        || options.text_align_last == shodo::style::TextAlignLast::Justify
        || !store.can_write(id, record_len(text))
    {
        return;
    }
    let Some(shaping) = shaping() else { return };
    // Intrinsic sizing returns widths. Shodo exposes glyphs on a materialized line.
    let result = p.next_line(
        cx.get_or_insert_default(),
        p.start_token(),
        options,
        &shodo::LineConstraint::new(100_000.0),
        &shodo::AtomicSizes::EMPTY,
    );
    capture_line(store, id, text, result, shaping);
}

fn capture_line(
    store: &dyn crate::TableGlyphRecorder,
    id: usize,
    text: &str,
    result: shodo::LineResult,
    shaping: TableGlyphStyle,
) {
    let shodo::LineResult::Line(line) = result else {
        return;
    };
    if line.break_reason() != shodo::BreakReason::End
        || line.writing_mode() != shodo::geometry::WritingMode::HorizontalTb
        || line.used_direction() != shodo::geometry::Direction::Ltr
    {
        return;
    }
    let mut fragments = line.fragments();
    let Some(shodo::Fragment::GlyphRun(run)) = fragments.next() else {
        return;
    };
    let origin = run.inline_start();
    if fragments.next().is_some()
        || origin.abs() >= EXACT_POSITION_LIMIT
        || run.text_range() != (0..text.len())
        || run.is_ellipsis()
        || run.bidi_level() != 0
        || run.embolden()
        || run.skew().is_some()
        || !run.normalized_coords().is_empty()
        || !run.variations().is_empty()
    {
        return;
    }
    let Some(font) = run.font_data() else { return };
    let Some(shaping) = shaping.with_language(run.language()) else {
        return;
    };
    let mut bytes = [0; MAX_RECORD];
    bytes[..8].copy_from_slice(&font.data.id().to_le_bytes());
    bytes[8..12].copy_from_slice(&font.index.to_le_bytes());
    let metrics = run.metrics();
    for (slot, value) in bytes[12..28].chunks_exact_mut(4).zip([
        run.font_size(),
        metrics.ascent,
        metrics.descent,
        run.inline_size(),
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    bytes[28] = text.len() as u8;
    bytes[29..33].copy_from_slice(&shaping.letter_spacing.to_le_bytes());
    bytes[33..37].copy_from_slice(&shaping.word_spacing.to_le_bytes());
    bytes[37] = shaping.numeric_features;
    bytes[38..46].copy_from_slice(&shaping.language);
    let glyph_start = HEADER + text.len();
    bytes[HEADER..glyph_start].copy_from_slice(text.as_bytes());
    let mut glyphs = run.glyphs();
    let mut pen = 0.;
    let len = record_len(text);
    let slots = bytes[glyph_start..len].chunks_exact_mut(GLYPH_BYTES);
    for ((cluster, _), slot) in text.char_indices().zip(slots) {
        let Some(glyph) = glyphs.next() else { return };
        if !valid_advance(glyph.advance)
            || glyph.cluster as usize != cluster
            || glyph.inline_position.abs() >= EXACT_POSITION_LIMIT
            || f64::from(glyph.inline_position) - f64::from(origin) != f64::from(pen)
            || glyph.block_offset != 0.
        {
            return;
        }
        slot[..4].copy_from_slice(&glyph.id.to_le_bytes());
        slot[4..].copy_from_slice(&glyph.advance.to_le_bytes());
        pen += glyph.advance;
    }
    if glyphs.next().is_none() && pen == run.inline_size() {
        store.write(id, &bytes[..len]);
    }
}

fn valid_advance(advance: f32) -> bool {
    advance.is_finite() && advance >= 0.0
}

fn validated_advance(record: &[u8], text: &str, mut visit: impl FnMut(Glyph)) -> Option<f32> {
    let glyph_start = HEADER + text.len();
    if record.len() != record_len(text)
        || record[28] as usize != text.len()
        || &record[HEADER..glyph_start] != text.as_bytes()
    {
        return None;
    }
    let word = |i| u32::from_le_bytes(record[i..i + 4].try_into().unwrap());
    let metric = |i| f32::from_bits(word(i));
    let mut pen = 0.;
    for (i, (start, ch)) in text.char_indices().enumerate() {
        let offset = glyph_start + i * GLYPH_BYTES;
        let advance = metric(offset + 4);
        if !valid_advance(advance) {
            return None;
        }
        visit(Glyph {
            id: word(offset),
            advance,
            x_offset: 0.,
            y_offset: 0.,
            text_range: start..start + ch.len_utf8(),
        });
        pen += advance;
    }
    let advance = metric(24);
    if !advance.is_finite() || pen != advance {
        return None;
    }
    Some(advance)
}

fn decode(record: &[u8], text: &str) -> Option<MeasuredTableCell> {
    let mut glyphs = Vec::with_capacity(text.chars().count());
    let advance = validated_advance(record, text, |glyph| glyphs.push(glyph))?;
    let word = |i| u32::from_le_bytes(record[i..i + 4].try_into().unwrap());
    let metric = |i| f32::from_bits(word(i));
    Some(MeasuredTableCell {
        text: text.into(),
        face: FontId::from_blob_index(u64::from_le_bytes(record[..8].try_into().unwrap()), word(8)),
        shaping: TableGlyphStyle {
            letter_spacing: metric(29),
            word_spacing: metric(33),
            numeric_features: record[37],
            language: record[38..46].try_into().unwrap(),
        },
        size: metric(12),
        ascent: metric(16),
        descent: metric(20),
        advance,
        glyphs,
    })
}

/// Glyphs and metrics retained from measuring one table cell.
#[derive(Debug)]
pub struct MeasuredTableCell {
    text: Box<str>,
    face: FontId,
    shaping: TableGlyphStyle,
    size: f32,
    ascent: f32,
    descent: f32,
    advance: f32,
    glyphs: Vec<Glyph>,
}

impl MeasuredTableCell {
    /// Measured advance of the single-line glyph run, in CSS pixels.
    pub fn advance(&self) -> f32 {
        self.advance
    }

    /// Maximum size of an encoded record, in bytes.
    pub const MAX_RECORD_BYTES: usize = MAX_RECORD;

    /// Decode a record for the given cell text. For eligible text, the callback
    /// receives the exact record-sized buffer and returns whether it filled it.
    pub fn from_record(text: &str, read: impl FnOnce(&mut [u8]) -> bool) -> Option<Self> {
        Self::read_record(text, read, decode)
    }

    /// Read the validated single-line advance without allocating text or glyphs.
    pub fn advance_from_record(text: &str, read: impl FnOnce(&mut [u8]) -> bool) -> Option<f32> {
        Self::read_record(text, read, |record, text| {
            validated_advance(record, text, |_| {})
        })
    }

    fn read_record<T>(
        text: &str,
        read: impl FnOnce(&mut [u8]) -> bool,
        decode: impl FnOnce(&[u8], &str) -> Option<T>,
    ) -> Option<T> {
        if !eligible_text(text) {
            return None;
        }
        let mut bytes = [0; MAX_RECORD];
        let record = &mut bytes[..record_len(text)];
        if !read(record) {
            return None;
        }
        decode(record, text)
    }

    /// Replace a sample's text and glyphs when the cell text, font, spacing,
    /// language and numeric features match and the glyphs fit the available
    /// width. Explicit OpenType feature settings are ineligible. The caller
    /// supplies the sample for the column, verifies the cell geometry, and
    /// assigns the target origin, line and source. The caller must verify
    /// equivalent paint styles and coordinate
    /// systems for both cells. Color, shadows and transform belong to the
    /// sample. Stored advances include the measured cell's glyph spacing.
    /// The sample must cover its whole paragraph as a single run on one line.
    /// Samples with page-positioned decoration segments are declined.
    /// After replacement the sample borrows the caller's text and owns its glyphs.
    /// A declined replacement leaves the sample intact.
    pub fn apply<'a>(
        &self,
        sample: &mut PositionedGlyphRun<'a>,
        text: &'a str,
        available_width: f32,
    ) -> bool {
        if text != self.text.as_ref()
            || sample.font.id != self.face
            || sample.font_size != self.size
            || sample.ascent != self.ascent
            || sample.descent != self.descent
            || sample.text_offset != 0
            || sample.letter_box.is_some()
            || !sample.decorations.is_empty()
            || !sample.variations.is_empty()
            || !sample.normalized_coords.is_empty()
            || sample.synthesis != Default::default()
            || !available_width.is_finite()
            || self.advance > available_width
            || sample.table_glyph_style() != Some(self.shaping)
        {
            return false;
        }
        sample.text = text;
        sample.advance = self.advance;
        sample.glyphs.clone_from(&self.glyphs);
        true
    }
}

#[cfg(test)]
mod tests;
