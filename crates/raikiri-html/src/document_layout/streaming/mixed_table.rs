//! Stage uniform page ranges around bounded windows of potentially wrapping rows.
use super::{
    DocumentLayout, HtmlDocument, PageSink, ParseError, RenderError, StreamPage, TableTextRows,
    UncascadedDocument, body_rows, ending_sample,
};
use crate::sink::row_store::TableWindows;

pub(super) struct MixedTableOptions<'a> {
    pub(super) window_size: usize,
    pub(super) page_limit: u32,
    pub(super) signal: Option<&'a raikiri_traits::AbortSignal>,
    pub(super) needs_replay: &'a std::cell::Cell<bool>,
}

pub(super) fn stage(
    windows: &mut TableWindows,
    sink: &mut impl PageSink,
    sample: &DocumentLayout,
    options: MixedTableOptions<'_>,
    render: impl Fn(UncascadedDocument) -> Result<(HtmlDocument, DocumentLayout), RenderError>,
) -> Result<Option<u32>, RenderError> {
    let MixedTableOptions {
        window_size,
        page_limit,
        signal,
        needs_replay,
    } = options;
    let mut attempted = false;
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
        let widths: Vec<_> = page
            .fragments()
            .filter(|f| dom.local_name(f.node()) == Some("td") && dom.parent(f.node()) == row)
            .filter_map(|f| Some(f.content_rect()?.width))
            .collect();

        for start in (0..total).step_by(128) {
            if signal.is_some_and(|s| s.is_aborted()) {
                return Ok(None);
            }
            if let Some(range) = windows
                .rows_exceeding_widths(start..(start + 128).min(total), &widths, &mut ordinal)
                .map_err(ParseError::Io)?
            {
                let (lo, hi) = range.into_inner();
                if let Some((start, end)) = groups.last_mut()
                    && lo - *end <= 6 * middle
                {
                    *end = hi;
                    if hi - *start > window_size {
                        return Ok(None);
                    }
                } else if groups.len() < window_size {
                    groups.push((lo, hi));
                } else {
                    return Ok(None);
                }
            }
        }
        if groups.is_empty() || middle == 0 {
            return Ok(None);
        }

        // A wrapping row anywhere in the initial sample can change its middle
        // pages. Take the template from a full measured span of fitting rows.
        let template_rows = (4 * middle + 1).min(window_size);
        let mut template_start = 0;
        for &(start, end) in &groups {
            if start - template_start >= template_rows {
                break;
            }
            template_start = end + 1;
        }
        if total - template_start < template_rows {
            return Ok(None);
        }
        let alternate;
        let template = if template_start == 0 && ending_sample(sample, total).is_some() {
            sample
        } else {
            alternate = render(
                windows
                    .document(template_start..template_start + template_rows)
                    .map_err(ParseError::Io)?,
            )?
            .1;
            &alternate
        };
        if template.pages().len() < 3 {
            return Ok(None);
        }
        let middle = body_rows(template.page_at(1));
        let first = body_rows(template.page_at(0));
        if middle == 0 {
            return Ok(None);
        }
        let mut emitted = 0u32;
        let mut range_start = 0;
        let mut range_ordinal = 0;
        let group_count = groups.len();
        for (group_index, (first_exception, last_exception)) in groups.into_iter().enumerate() {
            let first_rows = if group_index == 0 { first } else { middle };
            let cut = if first_exception > range_start + first_rows + 2 * middle {
                range_start
                    + first_rows
                    + ((first_exception - range_start - first_rows) / middle
                        - usize::from(group_count <= 2))
                        * middle
            } else if group_index == 0 {
                0
            } else {
                return Ok(None);
            };
            let guard = cut.saturating_sub(middle);
            let end = last_exception
                .saturating_add(if group_count > 2 {
                    middle + 1
                } else if group_count > 1 {
                    2 * middle
                } else {
                    4 * middle
                })
                .min(total);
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
            if complete <= skip {
                return Ok(None);
            }
            let next = if end == total {
                total
            } else {
                guard + positions(complete).min().unwrap_or(0)
            };
            if !(next > last_exception
                && positions(skip).min().is_some_and(|n| guard + n == cut)
                && positions(complete - 1)
                    .max()
                    .is_some_and(|n| guard + n + 1 == next)
                && (skip == 0 || positions(0).max().is_some_and(|n| guard + n + 1 == cut))
                && ending_sample(template, total).is_some()
                && body_rows(template.page_at(1)) == middle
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

            if !template.pages().all(|p| p.margin_boxes().is_empty()) {
                return Ok(None);
            }
            let suffix_pages = (total - next).div_ceil(middle);
            let final_group = group_index + 1 == group_count;
            let ending = if final_group && next < total {
                let last = (total - next - 1) % middle + 1;
                let normal_first = body_rows(template.page_at(0));
                let Some(start) = total.checked_sub(last + normal_first) else {
                    return Ok(None);
                };
                let ending = render(windows.document(start..total).map_err(ParseError::Io)?)?.1;
                (ending.pages().len() == 2
                    && body_rows(ending.page_at(0)) == normal_first
                    && body_rows(ending.page_at(1)) == last
                    && ending.pages().all(|p| p.margin_boxes().is_empty()))
                .then_some(ending)
            } else {
                None
            };
            if needs_replay.get() || (final_group && next < total && ending.is_none()) {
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
            if count as usize != prefix_pages || rows.next != cut {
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
                // The scan verified the column count for every row after the final
                // exception. Their cell ordinals form a suffix of the scanned cells.
                let suffix_ordinal = ordinal - (total - next) * widths.len();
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
                && !signal.is_some_and(|s| s.is_aborted())
            {
                return Ok(Some(count + n));
            }
        }
        Ok(None)
    })();
    if attempted && !matches!(result, Ok(Some(_))) {
        sink.discard_staged_table_pages();
    }
    result
}
