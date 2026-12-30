//! Stage uniform page ranges around bounded windows of potentially wrapping rows.
use super::{
    DocumentLayout, HtmlDocument, PageSink, ParseError, RenderError, StreamPage, TableTextRows,
    UncascadedDocument, body_rows, ending_sample,
};
use crate::sink::row_store::{SampleColumn, TableWindows};

pub(super) struct MixedTableOptions<'a> {
    pub(super) window_size: usize,
    pub(super) fixed_ranges: bool,
    pub(super) page_limit: u32,
    pub(super) signal: Option<&'a raikiri_traits::AbortSignal>,
    pub(super) needs_replay: &'a dyn Fn() -> bool,
}

pub(super) enum RangeResult {
    Completed(u32),
    WholeSample,
    Declined,
}

pub(super) fn stage(
    windows: &mut TableWindows,
    sink: &mut impl PageSink,
    sample: &DocumentLayout,
    options: MixedTableOptions<'_>,
    render: impl Fn(UncascadedDocument) -> Result<(HtmlDocument, DocumentLayout), RenderError>,
) -> Result<RangeResult, RenderError> {
    let MixedTableOptions {
        window_size,
        fixed_ranges,
        page_limit,
        signal,
        needs_replay,
    } = options;
    let mut attempted = false;
    let mut whole_sample = false;
    let result = (|| {
        let total = windows.len();
        let middle = body_rows(sample.page_at(1));
        let mut ordinal = 0;
        // Each gap must cover replay, lookahead and at least one reusable page.
        // Keep at most one pair of row offsets per row of the window budget.
        // Document layouts are rendered sequentially and released between groups.
        let mut groups: Vec<(usize, usize)> = Vec::new();
        let page = sample.page_at(1);
        let dom = page.dom();
        let row = page
            .fragments()
            .find(|f| {
                dom.local_name(f.node()) == Some("tr")
                    && dom.parent(f.node()).and_then(|p| dom.local_name(p)) == Some("tbody")
            })
            .map(|f| f.node());
        let mut sample_nodes = rustc_hash::FxHashMap::default();
        let mut columns: Vec<_> = page
            .fragments()
            .filter(|f| dom.local_name(f.node()) == Some("td") && dom.parent(f.node()) == row)
            .enumerate()
            .map(|(index, cell)| {
                let node = dom.children(cell.node()).next();
                if fixed_ranges && let Some(node) = node {
                    sample_nodes.insert(crate::RunSource::Text(node), index);
                }
                Some(SampleColumn {
                    width: cell.content_rect()?.width,
                    font_size: page.computed(cell.node())?.font_size.px(),
                    text: node.and_then(|n| dom.text(n)),
                    advances: None,
                    lines: 1,
                })
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        if !columns.is_empty() && !sample_nodes.is_empty() {
            let wrapped = sink.validates_wrapped_cells();
            if needs_replay() {
                return Ok(None);
            }
            for run in page.text_runs() {
                let Some(&index) = sample_nodes.get(&run.source) else {
                    continue;
                };
                let column = &mut columns[index];
                if wrapped {
                    column.lines = column.lines.max(run.line.index + 1);
                }
                for glyph in run.glyphs {
                    if let Some([byte @ 0..=127]) = run.text.as_bytes().get(glyph.text_range) {
                        let advances = column
                            .advances
                            .get_or_insert_with(|| Box::new([column.font_size * 0.5; 128]));
                        advances[usize::from(*byte)] = glyph.advance;
                    }
                }
            }
        }

        for start in (0..total).step_by(128) {
            if signal.is_some_and(|s| s.is_aborted()) {
                return Ok(None);
            }
            if let Some(range) = windows
                .candidate_wrapping_rows(
                    start..(start + 128).min(total),
                    &columns,
                    &mut ordinal,
                    fixed_ranges,
                )
                .map_err(ParseError::Io)?
            {
                let (lo, hi) = range.into_inner();
                if !record_group(&mut groups, lo, hi, 6 * middle, window_size) {
                    // Dense changes starting on the first page may be a repeating
                    // pattern. Offer one bounded sample before any pages are staged.
                    // The sink must still check each actual cell and page boundary.
                    whole_sample = fixed_ranges
                        && groups.len() == 1
                        && groups[0].0 < middle
                        && sink.validates_wrapped_cells();
                    return Ok(None);
                }
            }
        }
        if fixed_ranges && groups.is_empty() {
            whole_sample = true;
            return Ok(None);
        }
        let Some(span) = template_span(&groups, total, middle, window_size) else {
            return Ok(None);
        };
        let alternate;
        let template = if span.start == 0 && ending_sample(sample, total).is_some() {
            sample
        } else {
            alternate = render(windows.document(span).map_err(ParseError::Io)?)?.1;
            &alternate
        };
        let Some((_, first, _, _)) = ending_sample(template, total) else {
            return Ok(None);
        };
        let middle = body_rows(template.page_at(1));
        let mut emitted = 0u32;
        let mut range_start = 0;
        let mut range_ordinal = 0;
        let group_count = groups.len();
        for (group_index, (first_exception, last_exception)) in groups.into_iter().enumerate() {
            let first_rows = if group_index == 0 { first } else { middle };
            let Some(cut) = prefix_end(
                group_index,
                group_count,
                range_start,
                first_exception,
                first_rows,
                middle,
            ) else {
                return Ok(None);
            };
            let guard = cut.saturating_sub(middle);
            let end = last_exception.saturating_add(middle + 1).min(total);
            let skip = usize::from(cut != 0);
            let prefix_pages = if cut == range_start {
                0
            } else {
                (cut - range_start - first_rows) / middle + 1
            };
            let (doc, central) = render(windows.document(guard..end).map_err(ParseError::Io)?)?;
            let nodes = windows.body_row_nodes(&doc);
            let complete = central
                .pages()
                .len()
                .saturating_sub(usize::from(end < total));
            let positions = |j| {
                central
                    .page_at(j)
                    .fragments()
                    .filter_map(|f| nodes.binary_search(&(f.node().0 as usize)).ok())
            };
            let next = if end == total {
                total
            } else {
                guard
                    + central
                        .pages()
                        .len()
                        .checked_sub(1)
                        .and_then(|last| positions(last).min())
                        .unwrap_or(0)
            };
            if !(complete > skip
                && next > last_exception
                && positions(skip).min().is_some_and(|n| guard + n == cut)
                && positions(complete - 1)
                    .max()
                    .is_some_and(|n| guard + n + 1 == next)
                && (skip == 0 || positions(0).max().is_some_and(|n| guard + n + 1 == cut))
                && template.pages().all(|p| p.margin_boxes().is_empty())
                && central.pages().all(|p| p.margin_boxes().is_empty())
                && emitted as usize + prefix_pages + complete - skip
                    + if group_index + 1 == group_count {
                        (total - next).div_ceil(middle)
                    } else {
                        0
                    }
                    <= page_limit as usize)
            {
                return Ok(None);
            }

            let suffix_pages = (total - next).div_ceil(middle);
            let final_group = group_index + 1 == group_count;
            let ending = if final_group && next < total {
                let last = (total - next - 1) % middle + 1;
                let normal_first = first;
                let start = total.saturating_sub(last + normal_first);
                let ending = render(windows.document(start..total).map_err(ParseError::Io)?)?.1;
                (ending.pages().len() == 2
                    && body_rows(ending.page_at(0)) == normal_first
                    && body_rows(ending.page_at(1)) == last
                    && ending.pages().all(|p| p.margin_boxes().is_empty()))
                .then_some(ending)
            } else {
                None
            };
            if needs_replay() || (final_group && next < total && ending.is_none()) {
                return Ok(None);
            }

            let mut rows = TableTextRows {
                windows,
                signal,
                next: range_start,
                next_cell: range_ordinal,
                start: range_start,
                end: cut,
            };
            attempted = true;
            let prefix = if cut == range_start {
                Some(0)
            } else {
                sink.stage_table_sample(template, template, &mut rows)
                    .map_err(RenderError::Io)?
            };
            let Some(count) = prefix else {
                return Ok(None);
            };
            // A sink can change shared fonts even when it accepts a range.
            // Do not mix a stale template with newly laid out exception rows.
            if count as usize != prefix_pages || rows.next != cut || needs_replay() {
                return Ok(None);
            }

            let mut count = emitted + count;
            for j in skip..complete {
                if signal.is_some_and(|s| s.is_aborted()) {
                    return Ok(None);
                }
                if !sink
                    .stage_table_page(StreamPage::from_window(&central, j, count, count + 1))
                    .map_err(RenderError::Io)?
                    || needs_replay()
                {
                    return Ok(None);
                }
                count += 1;
            }

            if !final_group {
                // Only body cells consume ordinals. Count them in the restored rows
                // already used for layout, excluding the replay and lookahead rows.
                range_ordinal = rows.next_cell
                    + nodes[cut - guard..next - guard]
                        .iter()
                        .map(|&id| doc.dom().get_node(id).unwrap().children.len())
                        .sum::<usize>();
                range_start = next;
                emitted = count;
                continue;
            }
            let suffix = if let Some(ending) = ending {
                if signal.is_some_and(|s| s.is_aborted()) {
                    return Ok(None);
                }
                // The scan verified the column count for every row after the final
                // exception. Their cell ordinals form a suffix of the scanned cells.
                let suffix_ordinal = ordinal - (total - next) * columns.len();
                let mut rows = TableTextRows {
                    windows,
                    signal,
                    next,
                    next_cell: suffix_ordinal,
                    start: next,
                    end: total,
                };
                sink.stage_table_sample(template, &ending, &mut rows)
                    .map_err(RenderError::Io)?
                    .filter(|_| rows.next == total)
            } else {
                Some(0)
            };
            if let Some(n) = suffix
                && n as usize == suffix_pages
                && !needs_replay()
            {
                return Ok(Some(count + n));
            }
        }
        Ok(None)
    })();
    if attempted && !matches!(result, Ok(Some(_))) {
        sink.discard_staged_table_pages();
    }
    result.map(|count| match count {
        Some(count) => RangeResult::Completed(count),
        None if whole_sample => RangeResult::WholeSample,
        None => RangeResult::Declined,
    })
}

fn record_group(
    groups: &mut Vec<(usize, usize)>,
    lo: usize,
    hi: usize,
    gap: usize,
    budget: usize,
) -> bool {
    if let Some((start, end)) = groups.last_mut()
        && lo - *end <= gap
    {
        *end = hi;
        return hi - *start <= budget;
    }
    if groups.len() == budget {
        return false;
    }
    groups.push((lo, hi));
    true
}

// Find a full measured span of fitting rows, so wrapping elsewhere in the
// initial sample cannot change the template's middle pages.
fn template_span(
    groups: &[(usize, usize)],
    total: usize,
    middle: usize,
    window_size: usize,
) -> Option<std::ops::Range<usize>> {
    if groups.is_empty() || middle == 0 {
        return None;
    }
    let rows = (4 * middle + 1).min(window_size);
    let mut start = 0;
    for &(first, last) in groups {
        if first - start >= rows {
            break;
        }
        start = last + 1;
    }
    (total - start >= rows).then_some(start..start + rows)
}

fn prefix_end(
    group_index: usize,
    group_count: usize,
    start: usize,
    exception: usize,
    first: usize,
    middle: usize,
) -> Option<usize> {
    if exception > start + first + 2 * middle {
        Some(
            start
                + first
                + ((exception - start - first) / middle - usize::from(group_count <= 2)) * middle,
        )
    } else {
        (group_index == 0).then_some(0)
    }
}

#[cfg(test)]
mod tests;
