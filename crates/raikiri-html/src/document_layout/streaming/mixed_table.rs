//! Stage uniform page ranges around a bounded window of potentially wrapping rows.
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
        let first = body_rows(sample.page_at(0));
        let mut ordinal = 0;
        let mut exception = None;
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
        let mut last_exception = 0;
        for start in (0..total).step_by(128) {
            if signal.is_some_and(|s| s.is_aborted()) {
                return Ok(None);
            }
            let batch = windows
                .read_text_rows(start..(start + 128).min(total), &mut ordinal)
                .map_err(ParseError::Io)?;
            for (j, row) in batch.iter().enumerate() {
                if row.len() != widths.len()
                    || row
                        .iter()
                        .zip(&widths)
                        .any(|(c, w)| windows.measured_cell(c).is_none_or(|m| m.advance() > *w))
                {
                    let first_exception = *exception.get_or_insert(start + j);
                    last_exception = start + j;
                    if last_exception - first_exception > window_size {
                        return Ok(None);
                    }
                }
            }
        }
        let Some(i) = exception else { return Ok(None) };
        if middle == 0 {
            return Ok(None);
        }

        let cut = if i > first + 2 * middle {
            first + ((i - first) / middle - 1) * middle
        } else {
            0
        };
        let guard = cut.saturating_sub(middle);
        let end = last_exception.saturating_add(4 * middle).min(total);
        let template_tail;
        let template = if cut == 0 && total - end >= window_size {
            template_tail = render(
                windows
                    .document(total - window_size..total)
                    .map_err(ParseError::Io)?,
            )?
            .1;
            &template_tail
        } else {
            sample
        };
        let skip = usize::from(cut != 0);
        let prefix_pages = if cut == 0 {
            0
        } else {
            (cut - first) / middle + 1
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
            && prefix_pages + complete - skip + (total - next).div_ceil(middle)
                <= page_limit as usize)
        {
            return Ok(None);
        }

        if !template.pages().all(|p| p.margin_boxes().is_empty()) {
            return Ok(None);
        }
        let suffix_pages = (total - next).div_ceil(middle);
        let ending = if next < total {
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
        if needs_replay.get() || (next < total && ending.is_none()) {
            return Ok(None);
        }

        let mut rows = TableTextRows {
            windows,
            signal,
            next: 0,
            next_cell: 0,
            start: 0,
            end: cut,
        };
        attempted = true;
        let prefix = if cut == 0 {
            Some(0)
        } else {
            sink.stage_table_sample(template, template, &mut rows)
                .map_err(RenderError::Io)?
        };
        let Some(mut count) = prefix else {
            return Ok(None);
        };
        if count as usize != prefix_pages || rows.next != cut {
            return Ok(None);
        }

        let mut ordinal = rows.next_cell;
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

        let suffix = if let Some(ending) = ending {
            for start in (cut..next).step_by(128) {
                windows
                    .read_text_rows(start..(start + 128).min(next), &mut ordinal)
                    .map_err(ParseError::Io)?;
            }
            let mut rows = TableTextRows {
                windows,
                signal,
                next,
                next_cell: ordinal,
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

        Ok(None)
    })();
    if attempted && !matches!(result, Ok(Some(_))) {
        sink.discard_staged_table_pages();
    }
    result
}
