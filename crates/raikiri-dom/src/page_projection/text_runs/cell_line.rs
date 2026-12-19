//! Direct projection for plain, horizontal table cells.
use super::{FontId, Glyph};
use std::ops::Range;

/// A single static face and baseline, with glyphs in painting order.
#[doc(hidden)]
#[non_exhaustive]
pub struct StandaloneCellLine {
    /// Font to match against the sampled cell.
    pub font: FontId,
    /// Size in CSS pixels.
    pub font_size: f32,
    /// Baseline from the top of the standalone paragraph.
    pub baseline: f32,
    /// UTF-8 byte range in the full paragraph.
    pub text_range: Range<usize>,
    /// Sum of advances in painting order.
    pub advance: f32,
    /// Glyphs relative to the line's left edge and baseline, with
    /// byte ranges relative to the start of the line's text.
    pub glyphs: Vec<Glyph>,
    /// Glyph indices after the first run where a new run begins.
    /// Preserve these boundaries when emitting text.
    pub run_starts: Vec<usize>,
}

impl crate::StandaloneText {
    /// Project a plain text line directly into a table's glyph buffer.
    ///
    /// Supply the original paragraph as `source`. Fall back to the general
    /// projection if the line cannot be represented by one horizontal face
    /// with contiguous runs and strictly increasing cluster offsets.
    #[doc(hidden)]
    pub fn project_cell_line(&self, index: usize, source: &str) -> Option<StandaloneCellLine> {
        let line = self.lines().get(index)?;
        if line.writing_mode().is_vertical()
            || line.used_direction() != shodo::geometry::Direction::Ltr
        {
            return None;
        }
        let mut glyphs = Vec::new();
        let mut run_starts = Vec::new();
        let mut face = None;
        let mut advance = 0.0;
        let mut start = None;
        let mut end = 0;
        let hang = self.hang_shift(index);
        for fragment in line.fragments() {
            let run = match fragment {
                shodo::Fragment::GlyphRun(run) => run,
                shodo::Fragment::InlineBox(_) => continue,
                _ => return None,
            };
            let axes = run.glyph_transform();
            if run.bidi_level() != 0
                || run.is_ellipsis()
                || run.embolden()
                || run.skew().is_some()
                || !run.variations().is_empty()
                || !run.normalized_coords().is_empty()
                || (axes.inline_x, axes.block_x, axes.inline_y, axes.block_y) != (1., 0., 0., 1.)
            {
                return None;
            }
            let font = run.font_data()?;
            let baseline = line.block_offset() + run.baseline();
            let current = (
                FontId::from_blob_index(font.data.into_raw_parts().1, font.index),
                run.font_size(),
                baseline,
            );
            let range = run.text_range();
            if let Some(previous) = face {
                check_continuation(previous, current, end, range.start)?;
                run_starts.push(glyphs.len());
            } else {
                face = Some(current);
            }
            if source.get(range.clone())? != line.text().get(range.clone())? {
                return None;
            }
            let first = *start.get_or_insert(range.start);
            end = range.end;
            // Match the general projection's rounding: each run advances
            // from its own origin before being rebased onto the line.
            let mut pen = run.glyph_origin(0)?.0 + hang;
            let shift = pen - advance;
            let mut iter = run.glyphs().enumerate().peekable();
            glyphs.reserve(iter.size_hint().0);
            while let Some((i, glyph)) = iter.next() {
                // For monotone clusters the next start is the exclusive end.
                let from = glyph.cluster as usize;
                let to = iter.peek().map_or(end, |(_, next)| next.cluster as usize);
                let text_range = cluster_range(source, &range, first, from, to)?;
                let (x, y) = run.glyph_origin(i)?;
                glyphs.push(Glyph {
                    id: glyph.id,
                    advance: glyph.advance,
                    x_offset: (x + hang - pen) + shift,
                    y_offset: (y + line.block_offset()) - baseline,
                    text_range,
                });
                advance += glyph.advance;
                pen += glyph.advance;
            }
        }
        let (font, font_size, baseline) = face?;
        Some(StandaloneCellLine {
            font,
            font_size,
            baseline,
            text_range: start?..end,
            advance,
            glyphs,
            run_starts,
        })
    }
}

// A projected line carries only one face, size, baseline and source span.
fn check_continuation(
    previous: (FontId, f32, f32),
    current: (FontId, f32, f32),
    previous_end: usize,
    start: usize,
) -> Option<()> {
    (previous == current && previous_end == start).then_some(())
}

fn cluster_range(
    source: &str,
    run: &Range<usize>,
    line_start: usize,
    from: usize,
    to: usize,
) -> Option<Range<usize>> {
    if from < run.start
        || to <= from
        || to > run.end
        || !source.is_char_boundary(from)
        || !source.is_char_boundary(to)
    {
        return None;
    }
    Some(from - line_start..to - line_start)
}

#[cfg(test)]
mod tests;
