//! Document-local backing storage for serialized body rows.

mod compact;
mod glyph_store;

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;

pub(crate) struct SampleColumn<'a> {
    pub(crate) lines: usize,
    pub(crate) width: f32,
    pub(crate) font_size: f32,
    pub(crate) text: Option<&'a str>,
    pub(crate) advances: Option<Box<[f32; 128]>>,
}

impl SampleColumn<'_> {
    fn predicts_sample_lines(&self, text: &str) -> bool {
        if self.lines == 1 {
            return self.predicts_single_line(text);
        }
        // Estimate only the location of replay windows. Word boundaries and
        // shaping may change the actual breaks, which the sink must verify.
        let advance = text
            .chars()
            .map(|c| {
                if c.is_ascii() {
                    self.advances
                        .as_ref()
                        .map_or(self.font_size * 0.5, |a| a[c as usize])
                } else {
                    self.font_size
                }
            })
            .sum::<f32>();
        advance > self.width * (self.lines - 1) as f32 && advance <= self.width * self.lines as f32
    }

    fn predicts_single_line(&self, text: &str) -> bool {
        if !text.is_ascii() {
            return text
                .chars()
                .map(|c| if c.is_ascii() { 0.5 } else { 1.0 })
                .sum::<f32>()
                * self.font_size
                <= self.width;
        }
        let fallback = self.font_size * 0.5;
        text.len() as f32 * fallback <= self.width
            || self.text == Some(text)
            || self.advances.as_ref().is_some_and(|advances| {
                text.bytes().map(|b| advances[usize::from(b)]).sum::<f32>() <= self.width
            })
    }
}

pub(super) struct RowStore {
    file: BufWriter<File>,
    ends: Vec<u64>,
    min_body_columns: usize,
    max_body_columns: usize,
    at_end: bool,
    closed: Vec<usize>,
    retained_source_ids: Vec<usize>,
    removed_nodes: usize,
    /// Arena size right after the last compaction. Comments and other
    /// non-row nodes stay behind, so the next compaction waits until the
    /// arena has at least doubled: each pass then copies no more nodes than
    /// were added since the previous one, which keeps the total linear. The
    /// price is that closed rows can wait in the arena until it doubles, so
    /// the arena peaks at about twice the retained nodes; the parser's node
    /// limit counts every allocation and still bounds both.
    retained_nodes: usize,
    #[cfg(test)]
    compactions: usize,
    row_source_ids: Vec<usize>,
}

struct CellSources {
    ids: Vec<usize>,
    limit: usize,
    count: usize,
}

impl CellSources {
    fn new(limit: usize) -> Self {
        Self {
            ids: Vec::new(),
            limit,
            count: 0,
        }
    }

    fn record(&mut self, id: usize) {
        self.count += 1;
        if self.ids.len() < self.limit {
            self.ids.push(id);
        }
    }
}

struct StoredCell<'a> {
    source_id: usize,
    text_id: Option<usize>,
    text: &'a str,
}

struct StoredRow<'a>(&'a [u8]);

impl<'a> StoredRow<'a> {
    fn next_cell(&mut self) -> io::Result<Option<StoredCell<'a>>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid stored table cell");
        let (cell_id, tail) = self.0.split_first_chunk::<8>().ok_or_else(invalid)?;
        let (text_id, tail) = tail.split_first_chunk::<8>().ok_or_else(invalid)?;
        let (len, tail) = tail.split_first_chunk::<8>().ok_or_else(invalid)?;
        let index = |bytes| usize::try_from(u64::from_le_bytes(bytes)).map_err(|_| invalid());
        let (value, rest) = tail.split_at_checked(index(*len)?).ok_or_else(invalid)?;
        let text = std::str::from_utf8(value).map_err(|_| invalid())?;
        self.0 = rest;
        Ok(Some(StoredCell {
            source_id: index(*cell_id)?,
            text_id: if text.is_empty() {
                None
            } else {
                Some(index(*text_id)?)
            },
            text,
        }))
    }
}

impl RowStore {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            file: BufWriter::new(tempfile::tempfile()?),
            ends: vec![0],
            min_body_columns: usize::MAX,
            max_body_columns: 0,
            at_end: true,
            closed: Vec::new(),
            retained_source_ids: Vec::new(),
            removed_nodes: 0,
            retained_nodes: 0,
            #[cfg(test)]
            compactions: 0,
            row_source_ids: Vec::new(),
        })
    }

    fn visit_rows(
        &mut self,
        range: Range<usize>,
        mut visit: impl FnMut(usize, StoredRow<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        let bytes = self.read_rows(range.clone())?;
        let base = self.ends[range.start];
        for (bounds, &source_id) in self.ends[range.start..=range.end]
            .windows(2)
            .zip(&self.row_source_ids[range])
        {
            let record = &bytes[(bounds[0] - base) as usize..(bounds[1] - base) as usize];
            visit(source_id, StoredRow(record))?;
        }
        Ok(())
    }

    fn source_id(&self, local: usize) -> usize {
        self.retained_source_ids
            .get(local)
            .copied()
            .unwrap_or_else(|| local + self.removed_nodes)
    }

    pub(super) fn append(&mut self, row: &[u8]) -> io::Result<()> {
        let start = *self.ends.last().expect("initial zero offset");
        let end = start
            .checked_add(row.len() as u64)
            .ok_or_else(|| io::Error::other("table row store is too large"))?;
        if !self.at_end {
            self.file.seek(SeekFrom::Start(start))?;
        }
        self.at_end = false;
        self.file.write_all(row)?;
        self.ends.push(end);
        self.at_end = true;
        Ok(())
    }

    pub(super) fn read_rows(&mut self, rows: Range<usize>) -> io::Result<Vec<u8>> {
        let bounds = self
            .ends
            .get(rows.start..=rows.end)
            .filter(|bounds| !bounds.is_empty())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "invalid table row range")
            })?;
        let start = bounds[0];
        let len = usize::try_from(bounds[bounds.len() - 1] - start)
            .map_err(|_| io::Error::other("table row window is too large"))?;
        let mut data = vec![0; len];
        self.at_end = false;
        self.file.seek(SeekFrom::Start(start))?;
        self.file.get_mut().read_exact(&mut data)?;
        Ok(data)
    }
}

#[cfg(test)]
mod tests;

pub(super) enum RowCapture {
    Recording(RowStore),
    Unsupported,
    Failed(io::Error),
}

impl RowCapture {
    pub(super) fn finish(self) -> io::Result<Option<RowStore>> {
        match self {
            Self::Recording(mut store) => {
                store.file.flush()?;
                Ok(Some(store))
            }
            Self::Unsupported => Ok(None),
            Self::Failed(error) => Err(error),
        }
    }
}

impl super::RaikiriTreeSink {
    fn capture_table_rows(&self) -> io::Result<std::rc::Rc<std::cell::RefCell<RowCapture>>> {
        let capture = std::rc::Rc::new(std::cell::RefCell::new(RowCapture::Recording(
            RowStore::new()?,
        )));
        self.row_capture.replace(Some(capture.clone()));
        Ok(capture)
    }

    pub(super) fn record_closed_table_row(
        &self,
        row: usize,
        capture: &std::cell::RefCell<RowCapture>,
    ) {
        use markup5ever::ns;

        let mut state = capture.borrow_mut();
        let RowCapture::Recording(store) = &mut *state else {
            return;
        };
        let names = self.qual_names.borrow();
        let html_tag = |id, tag: &str| {
            names.get(&id).is_some_and(|name| {
                name.ns == ns!(html) && AsRef::<str>::as_ref(&name.local) == tag
            })
        };
        if !html_tag(row, "tr")
            || !self
                .document
                .borrow()
                .parent_of(row)
                .is_some_and(|p| html_tag(p, "tbody"))
        {
            return;
        }
        self.flush_text();
        let document = self.document.borrow();
        let attrs = self.attributes.borrow();
        let has_attrs = |id| attrs.get(&id).is_some_and(|list| !list.is_empty());
        let serialize = || {
            if has_attrs(row) {
                return None;
            }
            let mut bytes = Vec::new();
            let cells = &document.get_node(row)?.children;
            for &cell in cells {
                if !html_tag(cell, "td") || has_attrs(cell) {
                    return None;
                }
                let children = &document.get_node(cell)?.children;
                if children.len() > 1 {
                    return None;
                }
                bytes.extend_from_slice(&(store.source_id(cell) as u64).to_le_bytes());
                let text_id = children
                    .first()
                    .map_or(0, |&child| store.source_id(child) as u64);
                bytes.extend_from_slice(&text_id.to_le_bytes());
                let length_at = bytes.len();
                bytes.extend_from_slice(&0u64.to_le_bytes());
                let start = bytes.len();
                for &child in &document.get_node(cell)?.children {
                    bytes.extend_from_slice(document.get_node(child)?.text_content()?.as_bytes());
                }
                let len = (bytes.len() - start) as u64;
                bytes[length_at..start].copy_from_slice(&len.to_le_bytes());
            }
            Some((bytes, cells.len()))
        };
        let row_id = row;
        match serialize() {
            Some((row, columns)) => {
                if let Err(error) = store.append(&row) {
                    *state = RowCapture::Failed(error);
                } else {
                    store.min_body_columns = store.min_body_columns.min(columns);
                    store.max_body_columns = store.max_body_columns.max(columns);
                    store.row_source_ids.push(store.source_id(row_id));
                    store.closed.push(row_id);
                }
            }
            None => *state = RowCapture::Unsupported,
        }
    }
}

// Retain the exact input until the whole table and its styles are known to be
// eligible. A fallback can then feed this prefix through ordinary checkpoints.
pub(crate) struct TableInput {
    parser: crate::input::Utf8Feed<
        crate::open_elements::OpenElementLimit<
            crate::attribute_limit::AttributeLimit<html5ever::Parser<compact::CompactSink>>,
        >,
    >,
    capture: std::rc::Rc<std::cell::RefCell<RowCapture>>,
    input: BufWriter<File>,
    bytes: u64,
    byte_limit: Option<u64>,
}

impl TableInput {
    pub(crate) fn new(limits: &raikiri_traits::RenderLimits) -> io::Result<Self> {
        let sink =
            super::RaikiriTreeSink::with_limits(limits.max_parse_warnings, limits.max_dom_nodes);
        let capture = sink.capture_table_rows()?;
        let node_budget = sink.dom_node_limit_signal();
        Ok(Self {
            parser: crate::input::Utf8Feed::new(
                crate::open_elements::OpenElementLimit::with_attribute_limit(
                    crate::attribute_limit::AttributeLimit::new(
                        html5ever::parse_document(compact::CompactSink(sink), Default::default()),
                        crate::attribute_limit::Dialect::Html,
                    )
                    .following(|parser| parser.tokenizer.sink.sink.0.tokenizer_progress()),
                )
                .stopping_at(node_budget),
            ),
            capture,
            input: BufWriter::new(tempfile::tempfile()?),
            bytes: 0,
            byte_limit: limits.max_input_bytes,
        })
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Result<bool, raikiri_traits::ParseError> {
        use raikiri_traits::{LimitKind, ParseError};
        self.bytes = self.bytes.saturating_add(bytes.len() as u64);
        if let Some(limit) = self.byte_limit
            && self.bytes > limit
        {
            return Err(ParseError::LimitExceeded {
                kind: LimitKind::InputBytes,
                limit,
                actual: self.bytes,
            });
        }
        self.input.write_all(bytes).map_err(ParseError::Io)?;
        for chunk in bytes.chunks(32 * 1024) {
            self.parser.feed(chunk)?;
            let builder = &self.parser.parser().parser().parser().tokenizer.sink;
            if let Some((limit, actual)) = builder.sink.dom_node_limit_error() {
                return Err(ParseError::LimitExceeded {
                    kind: LimitKind::DomNodes,
                    limit,
                    actual,
                });
            }
            if let Some((kind, limit, actual)) = self.parser.parser().exceeded_limit() {
                return Err(ParseError::LimitExceeded {
                    kind,
                    limit,
                    actual,
                });
            }
            compact::reclaim(builder, &self.capture);
            if !matches!(*self.capture.borrow(), RowCapture::Recording(_)) {
                break;
            }
        }
        let mut capture = self.capture.borrow_mut();
        if matches!(*capture, RowCapture::Failed(_))
            && let RowCapture::Failed(error) =
                std::mem::replace(&mut *capture, RowCapture::Unsupported)
        {
            return Err(ParseError::Io(error));
        }
        Ok(matches!(*capture, RowCapture::Recording(_)))
    }

    pub(super) fn finish(
        self,
    ) -> Result<
        (crate::types::UncascadedDocument, Option<RowStore>, File),
        raikiri_traits::ParseError,
    > {
        use raikiri_traits::{LimitKind, ParseError};
        let sink = &self.parser.parser().parser().parser().tokenizer.sink.sink;
        let limit = sink.max_dom_nodes;
        let signal = sink.dom_node_limit_signal();
        let document = self.parser.finish()?;
        if let Some(actual) = signal.get() {
            return Err(ParseError::LimitExceeded {
                kind: LimitKind::DomNodes,
                actual,
                limit: limit.expect("node limit exceeded"),
            });
        }
        let rows = self
            .capture
            .replace(RowCapture::Unsupported)
            .finish()
            .map_err(ParseError::Io)?;
        let input = Self::rewind_input(self.input).map_err(ParseError::Io)?;
        Ok((document, rows, input))
    }

    pub(crate) fn finish_windows(
        self,
        options: &crate::ParseOptions<'_>,
    ) -> Result<(Option<TableWindows>, File), raikiri_traits::ParseError> {
        let (shell, rows, input) = self.finish()?;
        let Some(mut windows) = rows.and_then(|rows| TableWindows::new(shell, rows)) else {
            return Ok((None, input));
        };
        windows.shell = crate::parse::finish_document(windows.shell, options)?;
        Ok((Some(windows), input))
    }

    pub(crate) fn recorded_rows(&self) -> usize {
        match &*self.capture.borrow() {
            RowCapture::Recording(store) => store.ends.len() - 1,
            _ => 0,
        }
    }

    pub(crate) fn into_replay(self) -> io::Result<File> {
        Self::rewind_input(self.input)
    }

    fn rewind_input(input: BufWriter<File>) -> io::Result<File> {
        let mut file = input.into_inner().map_err(|error| error.into_error())?;
        file.rewind()?;
        Ok(file)
    }
}

pub(crate) struct PlannedTableWindow {
    pub(crate) rows: Range<usize>,
    pub(crate) pages: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowColumns {
    Measure { templates: bool },
    Fixed,
}

pub(crate) struct TableWindows {
    shell: crate::types::UncascadedDocument,
    rows: RowStore,
    group: usize,
    columns: Option<raikiri_dom::layout::MeasuredTableColumns>,
    glyphs: Option<glyph_store::GlyphStore>,
}

/// The most nodes the document shell of table windows may keep. Each chunk
/// of rows that the columns are measured in copies, cascades and lays out
/// the whole shell again, so its size multiplies the work of every chunk;
/// a larger shell, such as a header of many rows, is laid out by replay,
/// which builds the whole table at once under the render's node limit.
const MAX_SHELL_NODES: usize = 4096;

/// The most data the document shell of table windows may keep in its text,
/// comments and attributes, for the same reason as [`MAX_SHELL_NODES`].
/// Stylesheet text is left out: its rules are built once and shared by
/// every chunk.
const MAX_SHELL_DATA_BYTES: usize = 64 * 1024;

impl TableWindows {
    fn new(shell: crate::types::UncascadedDocument, rows: RowStore) -> Option<Self> {
        let dom = &shell.dom;
        let mut table = None;
        let mut group = None;
        let mut data_bytes = 0usize;
        for (count, id) in dom.preorder(dom.root_index()).skip(1).enumerate() {
            if count >= MAX_SHELL_NODES {
                return None;
            }
            let node = dom.get_node(id)?;
            let parent = dom.parent_of(id).and_then(|p| dom.get_node(p)?.tag_name());
            if parent != Some("style") {
                data_bytes = data_bytes.saturating_add(node.data_byte_len());
                if data_bytes > MAX_SHELL_DATA_BYTES {
                    return None;
                }
            }
            if let Some(text) = node.text_content() {
                if !matches!(parent, Some("style" | "title" | "th" | "td"))
                    && !text
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c))
                {
                    return None;
                }
                continue;
            }
            let Some(tag) = node.tag_name() else { continue };
            if node.namespace_uri().is_some()
                || [
                    "id", "name", "href", "rowspan", "colspan", "style", "hidden",
                ]
                .iter()
                .any(|attr| node.attribute(attr).is_some())
            {
                return None;
            }
            match (parent, tag) {
                (None, "html")
                | (Some("html"), "head" | "body")
                | (Some("head"), "style" | "title" | "meta")
                | (Some("table"), "thead")
                | (Some("thead"), "tr")
                | (Some("tr"), "th" | "td") => {}
                (Some("body"), "table") if table.replace(id).is_none() => {}
                (Some("table"), "tbody") if group.is_none() && dom.parent_of(id) == table => {
                    group = Some(id);
                }
                _ => return None,
            }
        }
        Some(Self {
            shell,
            rows,
            group: group?,
            columns: None,
            glyphs: None,
        })
    }

    pub(crate) fn measurement_rules(
        &self,
        registrations: &[crate::ConsumerPropertyRegistration],
        limits: &raikiri_traits::RenderLimits,
    ) -> Result<raikiri_style::RuleTree, raikiri_traits::RenderError> {
        Ok(crate::cascade::build_rule_tree_with_limits(
            &self.shell,
            registrations,
            &limits.rule_tree_limits(),
        )?)
    }

    pub(crate) fn window_columns(
        &self,
        registrations: &[crate::ConsumerPropertyRegistration],
        limits: &raikiri_traits::RenderLimits,
        accepts_fixed: bool,
    ) -> Result<Option<WindowColumns>, raikiri_traits::RenderError> {
        let tree = self.measurement_rules(registrations, limits)?;
        if tree.permits_table_window_styles() {
            return Ok(Some(WindowColumns::Measure {
                templates: tree.permits_table_page_templates(),
            }));
        }
        Ok(
            (accepts_fixed && self.has_fixed_header() && tree.permits_fixed_table_windows())
                .then_some(WindowColumns::Fixed),
        )
    }

    fn has_fixed_header(&self) -> bool {
        let dom = &self.shell.dom;
        let mut headers = dom
            .preorder(self.table())
            .filter_map(|id| dom.get_node(id))
            .filter(|node| node.tag_name() == Some("tr"));
        let Some(header) = headers.next() else {
            return false;
        };
        let cells = header
            .children
            .iter()
            .filter_map(|id| dom.get_node(*id))
            .filter(|node| matches!(node.tag_name(), Some("td" | "th")))
            .count();
        // Collapsed-border overlaps can depend on a cell missing from this window.
        headers.next().is_none()
            && cells > 0
            && self.rows.min_body_columns == self.rows.max_body_columns
            && cells >= self.rows.max_body_columns
    }

    pub(crate) fn preferred_width(&self) -> Option<f32> {
        self.columns
            .as_ref()
            .map(|columns| columns.preferred_width())
    }

    pub(crate) fn table(&self) -> usize {
        self.shell
            .dom
            .parent_of(self.group)
            .expect("validated table body")
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.ends.len() - 1
    }

    pub(crate) fn read_text_rows(
        &mut self,
        range: Range<usize>,
        next_cell: &mut usize,
    ) -> io::Result<Vec<Vec<crate::TableTextCell>>> {
        let mut ordinal = *next_cell;
        let mut rows = Vec::with_capacity(range.len());
        self.rows.visit_rows(range, |_, mut record| {
            let mut cells = Vec::new();
            while let Some(cell) = record.next_cell()? {
                cells.push(crate::TableTextCell {
                    ordinal,
                    cell: raikiri_traits::NodeId(cell.source_id as u64),
                    node: cell.text_id.map(|id| raikiri_traits::NodeId(id as u64)),
                    text: cell.text.to_owned(),
                });
                ordinal += 1;
            }
            rows.push(cells);
            Ok(())
        })?;
        *next_cell = ordinal;
        Ok(rows)
    }

    pub(crate) fn candidate_wrapping_rows(
        &mut self,
        range: Range<usize>,
        columns: &[SampleColumn<'_>],
        ordinal: &mut usize,
        fixed_ranges: bool,
    ) -> io::Result<Option<std::ops::RangeInclusive<usize>>> {
        let mut exceptions = None;
        let mut row = range.start;
        self.rows.visit_rows(range, |_, mut stored| {
            let mut fits = true;
            let mut count = 0;
            while let Some(cell) = stored.next_cell()? {
                if fits {
                    fits = columns.get(count).is_some_and(|column| {
                        if fixed_ranges {
                            // Predict cheap candidates only. The opted-in sink shapes
                            // every replacement and checks the page before accepting.
                            return column.predicts_sample_lines(cell.text);
                        }
                        self.glyphs
                            .as_mut()
                            .and_then(|store| {
                                raikiri_dom::MeasuredTableCell::advance_from_record(
                                    cell.text,
                                    |bytes| store.read(*ordinal, bytes),
                                )
                            })
                            .is_some_and(|advance| advance <= column.width)
                    });
                }
                count += 1;
                *ordinal += 1;
            }
            if !fits || count != columns.len() {
                let first = *exceptions.get_or_insert(row..=row).start();
                exceptions = Some(first..=row);
            }
            row += 1;
            Ok(())
        })?;
        Ok(exceptions)
    }

    pub(crate) fn measured_cell(
        &mut self,
        cell: &crate::TableTextCell,
    ) -> Option<raikiri_dom::MeasuredTableCell> {
        let glyphs = self.glyphs.as_mut()?;
        raikiri_dom::MeasuredTableCell::from_record(&cell.text, |bytes| {
            glyphs.read(cell.ordinal, bytes)
        })
    }

    pub(crate) fn discard_glyph_records(&mut self) {
        self.glyphs = None;
    }

    pub(crate) fn measure_columns(
        &mut self,
        window_size: std::num::NonZeroUsize,
        glyph_budget: u64,
        measure: impl Fn(crate::types::UncascadedDocument) -> Result<(), raikiri_traits::RenderError>
        + Sync,
    ) -> Result<(), raikiri_traits::RenderError> {
        use raikiri_dom::layout::TableColumnMeasurements;

        fn finish_workers(
            handles: &mut Vec<
                std::thread::ScopedJoinHandle<'_, Result<(), raikiri_traits::RenderError>>,
            >,
            recorders: &mut Vec<std::sync::Arc<glyph_store::WindowRecorder>>,
            glyphs: &mut Option<glyph_store::GlyphStore>,
        ) -> Result<(), raikiri_traits::RenderError> {
            for handle in handles.drain(..) {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
            }
            if let Some(store) = glyphs {
                for recorder in recorders.drain(..) {
                    store.append(&recorder);
                }
            }
            Ok(())
        }

        let measurements = TableColumnMeasurements::default();
        let mut glyphs = glyph_store::GlyphStore::new(glyph_budget);
        let mut next_cell = 0;
        let len = self.len();
        // A full 512-row window can use eight workers. Bound the number of
        // live document shells, budgeting 64 rows per worker on smaller windows.
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        for start in (0..len).step_by(window_size.get()) {
            let end = start.saturating_add(window_size.get()).min(len);
            let count = workers.min(((end - start) / 64).max(1));
            let chunk = (end - start).div_ceil(count);
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(count - 1);
                let mut recorders = Vec::new();
                let measure = &measure;
                for first in (start..end).step_by(chunk) {
                    let last = first.saturating_add(chunk).min(end);
                    let store = glyphs.as_ref();
                    let mut sources =
                        CellSources::new(store.map_or(0, |s| s.source_limit(next_cell)));
                    let mut document = self
                        .document_with_cell_sources(
                            first..last,
                            (sources.limit > 0).then_some(&mut sources),
                        )
                        .map_err(raikiri_traits::ParseError::Io)?;
                    let first_cell = next_cell;
                    next_cell += sources.count;
                    // Near the cap, settle earlier workers before shaping this
                    // chunk so unused reservations are immediately available.
                    if !recorders.is_empty()
                        && !sources.ids.is_empty()
                        && store.is_some_and(|store| {
                            !store.fits_with_pending(first_cell, sources.ids.len(), &recorders)
                        })
                    {
                        finish_workers(&mut handles, &mut recorders, &mut glyphs)?;
                    }
                    if let Some(recorder) = glyphs
                        .as_ref()
                        .and_then(|store| store.window(first_cell, sources.ids))
                    {
                        measurements
                            .measure_window_with_recorder(&mut document.dom, recorder.clone());
                        recorders.push(recorder);
                    } else {
                        measurements.measure_window(&mut document.dom);
                    }
                    if last == end {
                        measure(document)?;
                    } else {
                        handles.push(
                            std::thread::Builder::new()
                                .spawn_scoped(scope, move || measure(document))
                                .map_err(raikiri_traits::RenderError::Io)?,
                        );
                    }
                }
                finish_workers(&mut handles, &mut recorders, &mut glyphs)
            })?;
        }
        self.glyphs = glyphs;
        self.columns = Some(measurements.finish());
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn plan_pages(
        &mut self,
        lookahead: std::num::NonZeroUsize,
        layout: impl FnMut(
            crate::types::UncascadedDocument,
        ) -> Result<
            (crate::HtmlDocument, crate::DocumentLayout),
            raikiri_traits::RenderError,
        >,
    ) -> Result<Option<Vec<PlannedTableWindow>>, raikiri_traits::RenderError> {
        self.plan_pages_with(lookahead, None, layout, |_, _| {
            Ok(std::ops::ControlFlow::Continue(()))
        })
    }

    pub(crate) fn plan_pages_with(
        &mut self,
        lookahead: std::num::NonZeroUsize,
        mut initial: Option<(Vec<usize>, crate::DocumentLayout)>,
        mut layout: impl FnMut(
            crate::types::UncascadedDocument,
        ) -> Result<
            (crate::HtmlDocument, crate::DocumentLayout),
            raikiri_traits::RenderError,
        >,
        mut visit: impl FnMut(
            &crate::DocumentLayout,
            Range<usize>,
        ) -> Result<std::ops::ControlFlow<()>, raikiri_traits::RenderError>,
    ) -> Result<Option<Vec<PlannedTableWindow>>, raikiri_traits::RenderError> {
        let mut plan = Vec::new();
        let mut overlap = Vec::new();
        let mut start = 0;
        let mut first_new = 0usize;
        let mut read_ahead = lookahead.get();
        while first_new < self.len() {
            // Replaying rows from the preceding page makes the first emitted header a
            // repeated header with the same paint treatment as the full table.
            let skip = usize::from(!plan.is_empty());
            let end = if self.len() - first_new <= lookahead.get() {
                self.len()
            } else {
                first_new + read_ahead
            };
            let rows = start..end;
            let (row_nodes, result) = match initial.take() {
                Some(sample) => sample,
                None => {
                    let shell = self
                        .document(rows.clone())
                        .map_err(raikiri_traits::ParseError::Io)?;
                    let (document, result) = layout(shell)?;
                    (self.body_row_nodes(&document), result)
                }
            };
            let Some((complete_pages, last_page, first_page_rows)) = self.page_prefix(
                rows.clone(),
                &row_nodes,
                &result,
                first_new,
                skip,
                &mut overlap,
            ) else {
                return Ok(None);
            };
            let next = last_page.end;
            if next <= first_new || complete_pages <= skip {
                return Ok(None);
            }
            // Keep one row beyond a predicted full page to confirm its break.
            // The prefix check still decides which pages are final.
            let last_page_rows = last_page.len();
            if last_page_rows > 0 && last_page_rows < lookahead.get() {
                read_ahead = ((lookahead.get() - 1) / last_page_rows) * last_page_rows + 1;
            }
            if visit(&result, skip..complete_pages)?.is_break() {
                return Ok(None);
            }
            plan.push(PlannedTableWindow {
                rows,
                pages: skip..complete_pages,
            });
            // A top margin can leave less room on the first page of each window.
            // Replay only the suffix predicted to fit there. The next window must
            // still confirm the exact break and all overlapping row rectangles.
            start = next - last_page_rows.min(first_page_rows);
            first_new = next;
        }
        Ok(Some(plan))
    }

    pub(crate) fn body_row_nodes(&self, document: &crate::HtmlDocument) -> Vec<usize> {
        let dom = document.dom();
        dom.get_node(self.group)
            .into_iter()
            .flat_map(|group| &group.children)
            .copied()
            .filter(|&id| dom.get_node(id).and_then(|node| node.tag_name()) == Some("tr"))
            .collect()
    }

    // Return the complete page count, last complete page’s row range and first page
    // row count. The last page of a nonfinal window can still change as more rows arrive.
    fn page_prefix(
        &self,
        range: Range<usize>,
        rows: &[usize],
        layout: &crate::DocumentLayout,
        first_new: usize,
        skip: usize,
        overlap: &mut Vec<raikiri_traits::PaintRect>,
    ) -> Option<(usize, Range<usize>, usize)> {
        if rows.len() != range.len() {
            return None;
        }
        let page_count = layout.pages().len();
        let complete = if range.end == self.len() {
            page_count
        } else {
            page_count.checked_sub(1)?
        };
        let mut next = 0;
        let mut confirmed = 0;
        let mut guard = 0;
        let mut first_page_rows = 0;
        let previous = std::mem::take(overlap);
        for (index, page) in layout.pages().enumerate() {
            let before = next;
            if index == skip && range.start + before != first_new {
                return None;
            }
            if index + 1 == complete {
                guard = before;
            }
            let mut first_fragment = true;
            for fragment in page.fragments() {
                let id = fragment.node().0 as usize;
                if let Ok(position) = rows.binary_search(&id) {
                    // A row can continue onto the next page within this window.
                    // Keep the replay page and both overlap boundaries unsplit.
                    let interior = index > skip && index + 1 < complete;
                    if std::mem::take(&mut first_fragment)
                        && interior
                        && position.checked_add(1) == Some(next)
                    {
                        continue;
                    }
                    if position != next {
                        return None;
                    }
                    if let Some(expected) = (range.start + position)
                        .checked_sub(first_new)
                        .and_then(|n| previous.get(n))
                        && (index != skip || *expected != fragment.rect())
                    {
                        return None;
                    }
                    if index >= complete {
                        overlap.push(fragment.rect());
                    }
                    next += 1;
                }
            }
            if next == before {
                return None;
            }
            if index == 0 {
                first_page_rows = next;
            }
            if index < complete {
                confirmed = next;
            }
        }
        (next == rows.len()).then_some((
            complete,
            range.start + guard..range.start + confirmed,
            first_page_rows,
        ))
    }

    pub(crate) fn document(
        &mut self,
        range: Range<usize>,
    ) -> io::Result<crate::types::UncascadedDocument> {
        self.document_with_cell_sources(range, None)
    }

    fn document_with_cell_sources(
        &mut self,
        range: Range<usize>,
        mut cell_sources: Option<&mut CellSources>,
    ) -> io::Result<crate::types::UncascadedDocument> {
        let mut dom = self.shell.dom.clone();
        if let Some(columns) = &self.columns {
            columns.apply_to_window(&mut dom);
        }
        let mut ids: Vec<_> = (0..dom.node_count())
            .map(|id| self.rows.source_id(id))
            .collect();
        self.rows.visit_rows(range, |row_id, mut stored| {
            ids.push(row_id);
            let row = dom.append_element(Some(self.group), "tr", None::<&str>);
            while let Some(cell) = stored.next_cell()? {
                ids.push(cell.source_id);
                // Only serialized body cells enter the recorder. Header cells and
                // other paragraph roots from the shared shell have no ordinal.
                if let Some(sources) = &mut cell_sources {
                    sources.record(cell.source_id);
                }
                let id = dom.append_element(Some(row), "td", None::<&str>);
                if let Some(text_id) = cell.text_id {
                    dom.append_text(id, cell.text);
                    ids.push(text_id);
                }
            }
            Ok(())
        })?;
        dom.set_window_source_ids(ids);
        Ok(crate::types::UncascadedDocument {
            dom,
            stylesheet_sources: self.shell.stylesheet_sources.clone(),
            user_stylesheet_sources: self.shell.user_stylesheet_sources.clone(),
            user_stylesheet_insertion_index: self.shell.user_stylesheet_insertion_index,
            warnings: self.shell.warnings.clone(),
            quirks_mode: self.shell.quirks_mode,
        })
    }
}
