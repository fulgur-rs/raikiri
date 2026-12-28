//! Measure the CSS `ch` and `lh` units with the inline engine's own fonts.

use super::style::map_font_families;
use raikiri_style::ChFontKey;
use raikiri_style::property::{FontOpticalSizing, FontStyle as CssFontStyle};
use shodo::font::{FontCollection, FontQuery};
use shodo::style::{FontStyle, InlineStyle};

/// The inline engine's query for the font `key` selects, or `None` when its
/// family list does not map.
fn font_query(key: &ChFontKey) -> Option<FontQuery> {
    let families = map_font_families(&key.family).ok()?;
    let style = match key.style {
        CssFontStyle::Italic => FontStyle::Italic,
        CssFontStyle::Oblique => FontStyle::Oblique(14.0),
        _ => FontStyle::Normal,
    };
    Some(FontQuery {
        families,
        weight: key.weight,
        style,
        ..FontQuery::default()
    })
}

/// Advance of U+0030 in the font `key` selects, in px.
///
/// The key carries the declaring element's family list, size, weight and
/// style, so a value inherited in `ch` keeps the font it was declared with.
/// When no face is selected, or the face has no `0`, the result is half the
/// size (CSS Values 4 §6.1.1), which is also what style resolution uses when
/// it cannot measure.
pub(crate) fn ch_advance(fonts: &FontCollection, key: &ChFontKey) -> f32 {
    let size = key.size.0;
    let Some(query) = font_query(key) else {
        return size * 0.5;
    };
    fonts.resolve_ch(&query, size).advance
}

/// What a text control is sized by in the font a key selects: the first
/// face that has `0`, as for the `ch` unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ControlFontMetrics {
    /// Average character width in px.
    pub(crate) average: f32,
    /// Width of the widest character in px, when the average is the face's
    /// own.
    pub(crate) widest: Option<f32>,
    /// Ascent above the baseline in px.
    pub(crate) ascent: f32,
    /// Descent below the baseline in px.
    pub(crate) descent: f32,
}

/// The metrics a text control in the font `key` selects from `fonts` is
/// sized by. The average character width is the `xAvgCharWidth` of the
/// face's `OS/2` table and the widest one the width of its bounding box in
/// the `head` table, each rounded to a whole pixel; a face without a
/// positive average takes the advance of `0` (see [`ch_advance`]) and has no
/// widest width. Without a face the ascent and descent split the font size
/// 4:1.
pub(crate) fn control_font_metrics(fonts: &FontCollection, key: &ChFontKey) -> ControlFontMetrics {
    let size = key.size.0;
    let face = font_query(key).and_then(|query| fonts.match_cluster(&query, "0"));
    let widths = face
        .as_ref()
        .and_then(|face| face_char_widths(fonts, face.id, size));
    let metrics = face.map(|face| fonts.metrics(face.id, size));
    ControlFontMetrics {
        average: widths.map_or_else(|| ch_advance(fonts, key), |(average, _)| average),
        widest: widths.map(|(_, widest)| widest),
        ascent: metrics.map_or(size * 0.8, |metrics| metrics.ascent),
        descent: metrics.map_or(size * 0.2, |metrics| metrics.descent),
    }
}

/// The rounded `OS/2` average and `head` bounding-box widths of the face
/// `id` at `size`, or `None` when the face states no positive average.
fn face_char_widths(
    fonts: &FontCollection,
    id: shodo::font::FontId,
    size: f32,
) -> Option<(f32, f32)> {
    use skrifa::raw::TableProvider;
    let data = fonts.font_data(id)?;
    let font = skrifa::FontRef::from_index(data.data.as_ref(), data.index).ok()?;
    let head = font.head().ok()?;
    let scale = size / f32::from(head.units_per_em());
    let average = f32::from(font.os2().ok()?.x_avg_char_width()) * scale;
    let widest = (f32::from(head.x_max()) - f32::from(head.x_min())) * scale;
    (average > 0.0 && average.is_finite()).then(|| (average.round(), widest.round()))
}

/// Advance of U+0030 in the font `key` selects from `fonts`, in px: the
/// `ch` unit as the inline engine measures it.
#[doc(hidden)]
pub fn measure_ch_advance(fonts: &FontCollection, key: &ChFontKey) -> f32 {
    ch_advance(fonts, key)
}

/// Used length of `line-height: normal` in the first available font `key`
/// selects from `fonts`, in px: the sum of its ascent, descent and line gap.
///
/// The inline engine measures it the way it sizes a `normal` line, so the
/// face is the [first available font](https://www.w3.org/TR/css-fonts-4/#first-available-font)
/// at the variation instance the key's weight, size and optical sizing
/// select. The key carries no `font-variation-settings`, so explicit axis
/// settings are not applied. `None` when the family list does not map.
#[doc(hidden)]
pub fn measure_normal_line_height(fonts: &FontCollection, key: &ChFontKey) -> Option<f32> {
    let query = font_query(key)?;
    Some(fonts.normal_line_height(&InlineStyle {
        font_families: query.families,
        font_size: key.size.0,
        font_weight: query.weight,
        font_style: query.style,
        font_optical_sizing: key.optical_sizing != FontOpticalSizing::None,
        ..InlineStyle::default()
    }))
}

#[cfg(test)]
mod tests;

/// The metrics, at the computed font size of `cv`, of the face that `cv`
/// selects for `text`, at the variation instance it renders `text` in, and
/// how far below the baseline the glyphs of `text` reach in it: the bottom
/// of their ink, `None` when no glyph has an outline. `None` when no face
/// is selected. Automatic optical sizing picks the instance for text drawn
/// at `optical_size` px.
pub(crate) fn text_font_metrics(
    fonts: &FontCollection,
    cv: &raikiri_style::ComputedValues,
    text: &str,
    optical_size: f32,
) -> Option<(shodo::font::FontMetrics, Option<f32>)> {
    use skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    let key = ChFontKey::new(
        cv.font_family.clone(),
        cv.font_size,
        cv.font_weight,
        cv.font_style,
        cv.font_optical_sizing,
    );
    let face = fonts.match_cluster(&font_query(&key)?, text)?;
    let data = fonts.font_data(face.id)?;
    let font = skrifa::FontRef::from_index(data.data.as_ref(), data.index).ok()?;
    // The axes the match sets, then automatic optical sizing unless
    // `font-variation-settings` sets `opsz`, then the axes it sets, as the
    // inline engine applies them.
    let authored: Vec<([u8; 4], f32)> = match &cv.font_variation_settings {
        raikiri_style::property::FontVariationSettings::Settings(values) => values
            .iter()
            .filter_map(|value| {
                Some((<[u8; 4]>::try_from(value.tag.as_bytes()).ok()?, value.value))
            })
            .collect(),
        _ => Vec::new(),
    };
    let optical = (cv.font_optical_sizing == raikiri_style::property::FontOpticalSizing::Auto
        && authored.iter().all(|(tag, _)| tag != b"opsz"))
    .then_some((*b"opsz", optical_size));
    let matched = face.variations.iter().map(|axis| (axis.tag, axis.value));
    let settings: Vec<_> = matched
        .chain(optical)
        .chain(authored)
        .map(|(tag, value)| (skrifa::Tag::new(&tag), value))
        .collect();
    let location = font.axes().location(settings);
    let metrics = fonts.metrics_with_coords(face.id, key.size.0, location.coords())?;
    let scale = key.size.0 / f32::from(font.head().ok()?.units_per_em());
    let charmap = font.charmap();
    let glyphs = font.glyph_metrics(skrifa::instance::Size::unscaled(), &location);
    let ink = text
        .chars()
        .filter_map(|ch| glyphs.bounds(charmap.map(ch)?))
        .map(|bounds| -bounds.y_min * scale)
        .reduce(f32::max);
    Some((metrics, ink))
}
