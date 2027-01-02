//! Push-style layout: feed HTML or XHTML bytes as they are produced and
//! receive the laid-out pages in order through a [`PageSink`].
//!
//! [`StreamingLayout`] parses each chunk as soon as it is fed. At intervals
//! based on [`CHECKPOINT_BYTES`] it lays out the document
//! parsed so far and hands the sink every page that no later input can
//! change (see the `frontier` module for what makes a page final). The
//! remaining pages arrive from [`StreamingLayout::finish`]. Content that
//! holds the whole document back, such as an open table or a selector like
//! `:last-child`, delays delivery but never changes the pages already
//! delivered.
//!
//! The pages are those of a batch layout of the whole input, except where
//! later content would have to change pages already delivered: that content
//! is left out and reported, as [`StreamingLayout`] lists.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

use raikiri_dom::generated_content::generated_origin;
use raikiri_style::property::{DisplayValue, PositionValue};
use raikiri_traits::{
    ConsumerPropertyEvent, ConsumerPropertyValue, FetchOutcome, FetchedResource, LayoutConfig,
    LimitKind, Method, NetworkError, NetworkProvider, NodeId, NodeKind, PageDefaults, ParseError,
    RenderError, RenderWarning, Request, WarningKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    AnchorIndex, DocumentLayout, LayoutOptions, LayoutStatus, Page, RunningElementLayout,
    layout_resumed,
};
use crate::document_parse::assemble_with_rules;
use crate::input::Utf8Feed;
use crate::open_elements::{HtmlDocumentParser, html_document_parser};
use crate::parse::finish_document;
use crate::render::ResumePoint;
use crate::sink::{collect_body_inline_stylesheet_ids, traced_handles, traced_xml_handles};
use crate::svg_rendering::SvgSettings;
use crate::types::UncascadedDocument;
use crate::xhtml::{XhtmlParser, xhtml_parser, xhtml_sink};
use crate::{
    ConsumerPropertyRegistration, HtmlDocument, MarginBox, RaikiriTreeSink, RenderResources,
    SvgRendering, build_rule_tree,
};
use frontier::{Frontier, final_page_count, open_html_elements, stable_frontier};
use resume::{can_resume, inside_subtrees, resume_point};

#[cfg(feature = "streaming-diagnostics")]
mod diagnostics;
mod mixed_table;
mod resume;
#[cfg(feature = "streaming-diagnostics")]
pub use diagnostics::StreamingDiagnostics;

/// Initial input bytes between layouts of the document parsed so far.
const CHECKPOINT_BYTES: usize = 64 * 1024;
const EARLY_HTML_BYTES: usize = 1024;
const TABLE_WINDOW_ROWS: usize = 512;

/// Every checkpoint cascades the whole document parsed so far, so a fixed
/// interval would make the cascade work of a stream grow with the square of
/// its length. Once the input passes this many intervals, the next
/// checkpoint waits for an eighth of the input cascaded last: the cascaded
/// prefixes then grow geometrically and their total stays below about nine
/// times the input.
const CHECKPOINT_GROWTH_DIVISOR: u64 = 8;

// Limit the work between deliveries without changing how pages are laid out.
fn resume_page_budget(delivered: usize) -> usize {
    delivered.saturating_add(delivered / 8).clamp(32, 512)
}

fn next_resume_interval(previous_bytes: u64, from: u32, bytes: u64, delivered: u32) -> usize {
    let pages = u64::from(delivered - from);
    let scaled = pages * CHECKPOINT_BYTES as u64;
    if pages < 8 || bytes > 2 * CHECKPOINT_BYTES as u64 || scaled < 8 * bytes {
        return 0;
    }
    // For dense input keep the usual interval if pages per byte rose
    // by more than 25% over the preceding input.
    if scaled > 12 * bytes
        && u128::from(pages) * u128::from(previous_bytes) * 4
            > u128::from(from) * u128::from(bytes) * 5
    {
        return 0;
    }
    let window = resume_page_budget(delivered as usize) as u64;
    // Leave room for a partial page and small changes in page density.
    ((window - window / 32) * bytes / pages) as usize
}

/// A plain body cell with its original document identities.
#[non_exhaustive]
pub struct TableTextCell {
    pub(crate) ordinal: usize,
    /// The cell element.
    pub cell: NodeId,
    /// The source text node, absent for an empty cell.
    pub node: Option<NodeId>,
    /// The decoded DOM text.
    pub text: String,
}

/// Sequential access to plain body rows. Each read holds at most 128 rows.
pub struct TableTextRows<'a> {
    windows: &'a mut crate::sink::row_store::TableWindows,
    signal: Option<&'a raikiri_traits::AbortSignal>,
    next: usize,
    next_cell: usize,
    start: usize,
    end: usize,
}

impl TableTextRows<'_> {
    /// Number of body rows supplied to this sample call.
    pub fn row_count(&self) -> usize {
        self.end - self.start
    }

    /// Whether this sample range starts at the first body row of the table.
    pub fn starts_table(&self) -> bool {
        self.start == 0
    }

    /// Whether this sample range ends at the last body row of the table.
    pub fn ends_table(&self) -> bool {
        self.end == self.windows.len()
    }

    /// Read glyphs retained during column measurement for a cell from this table.
    pub fn measured_cell(
        &mut self,
        cell: &TableTextCell,
    ) -> Option<raikiri_dom::MeasuredTableCell> {
        self.windows.measured_cell(cell)
    }

    /// Read the next batch, or an empty vector at the end.
    pub fn read_batch(&mut self) -> std::io::Result<Vec<Vec<TableTextCell>>> {
        if self.signal.is_some_and(|signal| signal.is_aborted()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "table read aborted",
            ));
        }
        let end = self.next.saturating_add(128).min(self.end);
        let rows = self
            .windows
            .read_text_rows(self.next..end, &mut self.next_cell)?;
        self.next = end;
        Ok(rows)
    }
}

/// Receiver of the pages of a [`StreamingLayout`].
pub trait PageSink {
    /// Value returned by [`PageSink::finish`] and, through it, by
    /// [`StreamingLayout::finish`].
    type Output;

    /// Receive one final page. Pages arrive once each, in page order.
    ///
    /// `events` holds the consumer property events of the elements whose
    /// first fragment is on this page, in document order. The page view is
    /// borrowed for this call only; draw it before returning. An error stops
    /// the layout, and [`StreamingLayout::finish`] returns it as
    /// [`RenderError::Io`].
    fn page(
        &mut self,
        page: StreamPage<'_>,
        events: Vec<ConsumerPropertyEvent>,
    ) -> std::io::Result<()>;

    /// Optionally paint a tentative table page into private sink state. The
    /// page has no margin boxes and its final document page count is unknown.
    /// Return true to retain it until finish. Returning false requests normal
    /// delivery. All retained pages must be reversible and externally invisible.
    fn stage_table_page(&mut self, _page: StreamPage<'_>) -> std::io::Result<bool> {
        Ok(false)
    }

    /// Opt into laying out definite-width fixed tables in windows. Return true
    /// when the sink expects to accept every page through
    /// [`PageSink::stage_table_page`] and can discard them together on replay.
    /// A sink may still decline or return an error during staging.
    fn accepts_fixed_table_pages(&self) -> bool {
        false
    }

    /// Opt into validating fixed-width row ranges in [`PageSink::stage_table_sample`].
    /// This also requires [`PageSink::accepts_fixed_table_pages`]. Fixed tables
    /// supply source text without measured glyph records. A candidate range
    /// is only a prediction. Shape every replacement cell's actual text using
    /// its applicable font and text layout style. Verify its column, usable
    /// width, wrapping, and row height against the supplied page layouts,
    /// including the first, continuation, repeated-header and ending geometry.
    /// If any cell or page cannot be verified, decline the range. All earlier
    /// tentative output must be reversible through [`PageSink::discard_staged_table_pages`].
    fn validates_fixed_table_sample_ranges(&self) -> bool {
        false
    }

    /// Validate every wrapped line before accepting fixed-table geometry.
    fn validates_wrapped_cells(&self) -> bool {
        false
    }

    /// Whether the sink can stage a whole plain table from a layout sample.
    fn wants_table_sample(&self) -> bool {
        false
    }

    /// Opt into mixing sampled row ranges with tentative pages from full layout.
    /// Each sample call consumes only the supplied range and returns the number
    /// of pages it appended. After earlier staged pages, use the repeated
    /// header geometry for the first page of a continuation. All pages from
    /// all ranges must be reversible together if a later range declines.
    /// When the range ends before the table, the ending sample is the same
    /// layout as the initial sample. Use its regular interior page for the
    /// end of that range.
    fn wants_table_sample_ranges(&self) -> bool {
        false
    }

    /// Maximum temporary bytes per document for measured glyphs and their index.
    /// Column measurement uses this budget before the sink is asked whether
    /// it wants a sample. Sinks that can already rule out using measured cells
    /// should return zero, the default, to skip recording.
    /// For large, mostly ASCII tables,
    /// 32 MiB is a suggested starting budget. Cells without a record remain
    /// available through their text in the sample.
    fn table_glyph_record_budget(&self) -> u64 {
        0
    }

    /// Try to stage the supplied rows at the column widths of the sample.
    /// Decline if the later rows cannot use its layout.
    /// Check each row against the sampled geometry, including line wrapping.
    /// Returning a page count accepts the input only after consuming all rows.
    fn stage_table_sample(
        &mut self,
        _sample: &DocumentLayout,
        _ending: &DocumentLayout,
        _rows: &mut TableTextRows<'_>,
    ) -> std::io::Result<Option<u32>> {
        Ok(None)
    }

    /// Opt into [`PageSink::stage_direct_table`] before locating exceptional rows.
    /// Requires both fixed range and wrapped cell validation.
    fn wants_direct_table(&self) -> bool {
        false
    }

    /// Try paginating a complete fixed table from a prefix with equal interior
    /// page row counts. Later rows can still wrap or require new page breaks.
    /// The validation, consumption, page limit and rollback requirements of
    /// [`PageSink::stage_variable_table`] apply. Declining resumes range detection.
    fn stage_direct_table(
        &mut self,
        _sample: &DocumentLayout,
        _rows: &mut TableTextRows<'_>,
        _page_limit: u32,
    ) -> std::io::Result<Option<u32>> {
        Ok(None)
    }

    /// Try to paginate a whole fixed table whose interior sample pages have
    /// different row counts. Only sinks validating fixed ranges and wrapped
    /// cells can receive this call. The sample is a prefix, not the table end.
    ///
    /// Verify the actual line breaks, row heights, headers and page boundaries
    /// through the last row. Return the number of pages staged, at most
    /// `page_limit`, after consuming all rows. On decline, cancellation, error
    /// or invalid count, [`PageSink::discard_staged_table_pages`] rolls back
    /// tentative output. The default declines without reading any rows.
    fn stage_variable_table(
        &mut self,
        _sample: &DocumentLayout,
        _rows: &mut TableTextRows<'_>,
        _page_limit: u32,
    ) -> std::io::Result<Option<u32>> {
        Ok(None)
    }

    /// Undo all tentative table pages before ordinary delivery or replay.
    fn discard_staged_table_pages(&mut self) {}

    /// Receive the final margin boxes of an earlier page that used
    /// `counter(pages)`. Called during [`StreamingLayout::finish`] in page
    /// order, before delivery of the remaining pages. Only the margins
    /// are being supplied again. The layout may omit earlier body fragments.
    ///
    /// The boxes replace the entire set, since a wider count can move its
    /// neighbours. Use [`Page::margin_box_running_element`] for running
    /// content. The page and boxes are borrowed only for this call.
    ///
    /// Return `true` to consume this page's boxes and omit them and their
    /// running elements from [`StreamSummary`]. The default returns `false`
    /// to collect them for [`Self::finish`]. An error stops delivery and
    /// is returned as [`RenderError::Io`] without calling [`Self::finish`].
    fn page_count_margins(
        &mut self,
        _page: &Page<'_>,
        _boxes: &[MarginBox],
    ) -> std::io::Result<bool> {
        Ok(false)
    }

    /// Called once after the last page, with values known only at the end.
    ///
    /// Not called when the layout fails or is aborted.
    fn finish(self, summary: StreamSummary) -> std::io::Result<Self::Output>;
}

/// One final page handed to [`PageSink::page`].
#[derive(Clone, Copy)]
pub struct StreamPage<'a> {
    layout: &'a DocumentLayout,
    page: Page<'a>,
}

impl<'a> StreamPage<'a> {
    /// Zero-based page index in the whole document.
    pub fn index(&self) -> u32 {
        self.page.index()
    }

    /// The laid-out page.
    ///
    /// A page delivered before the input ended does not know the number of
    /// pages: its [`Page::margin_boxes`] show a placeholder for
    /// `counter(pages)` and list it in [`crate::MarginBox::deferred`]. The
    /// placeholder has as many digits as the page limit
    /// ([`raikiri_traits::RenderLimits::max_document_pages`]) allows, and is
    /// shown in decimal where the requested counter style would make it far
    /// longer, as `symbolic` styles do. Write
    /// [`crate::DeferredSlot::text`] of [`StreamSummary::page_count`] in its
    /// place once [`PageSink::finish`] runs, or draw the page's margin boxes
    /// in [`PageSink::page_count_margins`] or from
    /// [`StreamSummary::page_count_margin_boxes`]. Pages
    /// delivered by [`StreamingLayout::finish`] show the real number.
    ///
    /// Nor does such a page know the whole height of a box that continues
    /// on later pages: [`crate::Fragment::content_rect`] of a fragment that
    /// is not the box's last spans only the content that arrived so far.
    /// Its top, its width and everything painted on the page match a layout
    /// of the whole document; a box whose painting turns on its whole
    /// height, such as one turned by a `transform`, or the root element's
    /// when images of the canvas background fill it, is not delivered before
    /// that height is known.
    pub fn page(&self) -> Page<'a> {
        self.page
    }

    pub(crate) fn from_window(
        layout: &'a DocumentLayout,
        local_index: usize,
        document_index: u32,
        total_pages: u32,
    ) -> Self {
        let mut page = layout.page_at(local_index);
        page.document_index = document_index;
        page.window_node_ids = true;
        page.page_count = total_pages;
        Self { layout, page }
    }

    /// The document's base URL, for resolving the targets of
    /// [`Page::links`]. See [`DocumentLayout::base_url`].
    pub fn base_url(&self) -> Option<&'a url::Url> {
        self.layout.base_url()
    }

    /// Lay running element `node` out at `width` CSS px. See
    /// [`DocumentLayout::layout_running_element`].
    pub fn layout_running_element(
        &self,
        node: NodeId,
        width: f32,
    ) -> Result<Option<&'a RunningElementLayout>, RenderError> {
        self.layout.layout_running_element(node, width)
    }
}

/// Values known only after the last page, passed to [`PageSink::finish`].
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct StreamSummary {
    /// Optional work counts, including the final parse and layout.
    #[cfg(feature = "streaming-diagnostics")]
    pub diagnostics: StreamingDiagnostics,
    /// Number of pages, the value of `counter(pages)`.
    pub page_count: u32,
    /// In-document link destinations of the whole document.
    pub anchors: AnchorIndex,
    /// Parse-time and layout-time warnings.
    pub warnings: Vec<RenderWarning>,
    /// Consumer property events of elements without a fragment on any page,
    /// in document order.
    pub unplaced_events: Vec<ConsumerPropertyEvent>,
    /// The margin boxes, laid out with the real page count, of every page
    /// that was delivered with a page count placeholder in its margin boxes,
    /// in page order. The page count can change the size of a margin box and
    /// of its neighbours, so these replace all margin boxes of the page.
    /// Pages consumed by [`PageSink::page_count_margins`] are omitted.
    pub page_count_margin_boxes: Vec<(u32, Vec<MarginBox>)>,
    /// The running elements that [`Self::page_count_margin_boxes`] show, in
    /// page and box order. Draw them in place of the boxes'
    /// [`MarginBox::text`], as [`Page::margin_box_running_element`]
    /// describes.
    pub page_count_running_elements: Vec<PageCountRunningElement>,
    /// The layouts that [`Self::page_count_running_elements`] place: each
    /// running element laid out once for each width it is shown at.
    pub page_count_running_layouts: Vec<RunningElementLayout>,
}

/// A running element shown by one of
/// [`StreamSummary::page_count_margin_boxes`].
#[derive(Debug)]
#[non_exhaustive]
pub struct PageCountRunningElement {
    /// Index of the page.
    pub page: u32,
    /// Index into the page's margin boxes in
    /// [`StreamSummary::page_count_margin_boxes`].
    pub margin_box: usize,
    /// Index into [`StreamSummary::page_count_running_layouts`] of the
    /// element laid out at the width of the margin box's content box. Pages
    /// showing an element at the same width share its layout.
    pub layout: usize,
    /// Where the origin of [`RunningElementLayout::page`] goes on the page,
    /// in CSS px.
    pub origin: (f32, f32),
}

/// Result of [`StreamingLayout::finish`].
#[derive(Debug)]
#[non_exhaustive]
pub enum StreamStatus<T> {
    /// Every page was delivered and the sink finished with this value.
    Completed(T),
    /// The abort signal fired. Pages delivered before the signal stay
    /// delivered; the sink is not finished.
    Aborted,
}

/// Lays out HTML that arrives in pieces and hands each page to a
/// [`PageSink`].
///
/// Feed the document with [`StreamingLayout::feed`] or through
/// [`std::io::Write`], then call [`StreamingLayout::finish`]. Layout starts
/// at intervals of 64 KiB and delivers pages no later input can change.
/// HTML started with [`StreamingLayout::feed`] also checks for final pages
/// at 1 KiB unless the prefix contains a potential table. This leaves the
/// first regular checkpoint at 64 KiB.
/// After a successful resume delivering at least 8 pages per 64 KiB, the next
/// interval can grow to 128 KiB depending on recent page density.
/// In long streams the interval is always at
/// least an eighth of the input last cascaded, keeping total cascade work
/// proportional to input size. Style sheets with selectors that depend on later
/// content (such as `:last-child`), and documents whose generated content
/// uses `target-counter()` or `target-counters()`, hold every page until the
/// end. Once pages are delivered, later layouts
/// usually resume after them, so the content of delivered pages takes no
/// more layout time or layout memory; the parsed document itself is kept
/// whole. Documents with `target-counter()`-style
/// lookups, and pages that begin inside a table, flex, grid or multi-column
/// container, are laid out from the start each time. Input must be UTF-8.
/// [`StreamingLayout::new`] parses it as HTML and
/// [`StreamingLayout::new_xhtml`] as XHTML.
/// HTML supplied through [`StreamingLayout::feed`] can also use table windows
/// when input ends before the first checkpoint and the table spans more
/// than one window.
/// The input byte cap and the other parse limits come from the
/// [`RenderResources`]. Only print media is supported.
///
/// Delivered pages never change, so content that would change them is left
/// out, each case reported in [`StreamSummary::warnings`] as
/// [`WarningKind::StreamingContentIgnored`]:
///
/// - `<style>` elements inside `<body>` are not applied; put style sheets in
///   `<head>`;
/// - a `position: fixed` element created after the first page was delivered
///   is not laid out;
/// - a `position: absolute` element created after the first page was
///   delivered is not laid out when part of it would land on a delivered
///   page;
/// - attributes added by a repeated `<html>` or `<body>` tag after the first
///   page was delivered are ignored.
///
/// ```
/// use raikiri_html::{
///     LayoutConfig, PageDefaults, PageSink, RenderResources, StreamPage, StreamStatus,
///     StreamSummary, StreamingLayout,
/// };
/// use std::io::{Read, Write};
///
/// struct CountPages(u32);
/// impl PageSink for CountPages {
///     type Output = u32;
///     fn page(
///         &mut self,
///         _page: StreamPage<'_>,
///         _events: Vec<raikiri_html::ConsumerPropertyEvent>,
///     ) -> std::io::Result<()> {
///         self.0 += 1;
///         Ok(())
///     }
///     fn finish(self, summary: StreamSummary) -> std::io::Result<u32> {
///         assert_eq!(self.0, summary.page_count);
///         Ok(self.0)
///     }
/// }
///
/// let resources = RenderResources::new();
/// let mut stream = StreamingLayout::new(
///     &resources, PageDefaults::default(), LayoutConfig::default(), CountPages(0),
/// );
/// write!(stream, "<p>Hello</p>")?;
/// let StreamStatus::Completed(pages) = stream.finish()? else { unreachable!() };
/// assert_eq!(pages, 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct StreamingLayout<'r, 'a, S> {
    /// Only uncascaded source nodes are recycled, never layout-owned nodes.
    recycled_snapshot: Option<raikiri_dom::Document>,
    settings: Settings<'r, 'a>,
    sink: S,
    input: StreamInput,
    table_prefix: Option<Vec<u8>>,
    feed_started: bool,
    table_input: Option<crate::sink::row_store::TableInput>,
    input_bytes: u64,
    /// Input bytes fed since the last checkpoint.
    unchecked_bytes: usize,
    checkpoint_bytes: usize,
    resume_interval: usize,
    /// Input bytes that have reached the parser; `input_bytes` also counts
    /// the rest of the chunk being fed.
    parsed_bytes: u64,
    /// Value of `parsed_bytes` when the last checkpoint copied the document.
    cascaded_bytes: u64,
    /// The style sheets hold selectors that depend on later content, or
    /// generated content reads counters at other elements with
    /// `target-counter()`, so no page is final before the input ends: later
    /// checkpoints are skipped.
    no_final_pages: bool,
    /// Checkpoints that cascaded the document.
    #[cfg(test)]
    cascades: usize,
    /// What the pages delivered so far fix for later layouts.
    progress: Progress,
    /// The abort signal fired during a checkpoint.
    aborted: bool,
    /// The first input failure. [`StreamingLayout::feed`] returns it to its
    /// caller; a failure inside [`std::io::Write`] is kept here for
    /// [`StreamingLayout::finish`].
    failure: Failure,
}

/// A fragment's node ID is usually a dense arena index. Keep one bit
/// per ID, allocating words only where fragments actually occurred.
#[derive(Default)]
struct DeliveredNodes {
    words: FxHashMap<u64, u64>,
}

impl DeliveredNodes {
    fn extend(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        for NodeId(id) in nodes {
            *self.words.entry(id / 64).or_default() |= 1 << (id % 64);
        }
    }

    fn contains(&self, NodeId(id): NodeId) -> bool {
        self.words
            .get(&(id / 64))
            .is_some_and(|word| word & (1 << (id % 64)) != 0)
    }
}

/// What the pages delivered so far fix for the later layouts of a stream.
#[derive(Default)]
struct Progress {
    #[cfg(feature = "rendering-diagnostics")]
    history: crate::rendering_diagnostics::StreamHistory,
    /// Pages already handed to the sink.
    delivered: u32,
    /// Node count of the document whose pages were delivered first. Fixed
    /// positioned elements created after that are not laid out: they would
    /// repeat on pages already delivered.
    late_nodes_from: Option<usize>,
    /// Absolutely positioned elements created after the first delivery that
    /// landed on delivered pages, and are left out of every later layout.
    hidden_late: Vec<usize>,
    /// Where the next layout resumes, after the pages already delivered.
    resume: Option<ResumePoint>,
    /// Names of the pages already delivered, in page order.
    page_names: Vec<Option<String>>,
    /// Nodes with a fragment on a page already delivered.
    delivered_nodes: DeliveredNodes,
    /// Anchors on the pages already delivered.
    delivered_anchors: AnchorIndex,
    /// Layout-time warnings of earlier layouts, which a resumed layout
    /// does not repeat for the content it leaves out.
    earlier_warnings: EarlierWarnings,
}

impl Progress {
    /// Lay `document` out after the delivered pages, resuming when the
    /// document allows it, and leaving out the late boxes and the consumer
    /// property events of delivered nodes. Records the layout's warnings for
    /// later resumed layouts. Returns `None` when the abort signal fires.
    fn lay_out(
        &mut self,
        settings: &Settings<'_, '_>,
        document: HtmlDocument,
    ) -> Result<Option<LaidOut>, RenderError> {
        let resume = self
            .resume
            .as_ref()
            .filter(|_| can_resume(&document, self.late_nodes_from));
        #[cfg(feature = "rendering-diagnostics")]
        let mut start = 0;
        #[cfg(feature = "rendering-diagnostics")]
        crate::rendering_diagnostics::record(|work| start = work.schedules.len());
        let Some((document, laid_out, mut events)) = settings.layout_without_late_boxes(
            document,
            self.late_nodes_from,
            self.delivered,
            &mut self.hidden_late,
            resume,
        )?
        else {
            return Ok(None);
        };
        #[cfg(feature = "rendering-diagnostics")]
        crate::rendering_diagnostics::record(|work| {
            if resume.is_some()
                && settings.last_resumed.get()
                && let Some(pass) = work.schedules.get_mut(start)
            {
                self.history.observe(pass);
            } else {
                self.history.fresh();
            }
        });
        drop_delivered_events(&mut events, &self.delivered_nodes);
        let left_out = settings.left_out(&document, resume);
        self.earlier_warnings.record(&laid_out, &left_out);
        Ok(Some((document, laid_out, events)))
    }
}

/// What every layout of one stream shares.
struct Settings<'r, 'a> {
    #[cfg(feature = "streaming-diagnostics")]
    diagnostics: std::cell::Cell<StreamingDiagnostics>,
    /// The stream's copy of the caller's resources, whose response byte
    /// budget every parse and layout of the stream shares.
    resources: RenderResources<'a>,
    defaults: PageDefaults,
    config: LayoutConfig,
    consumer_properties: &'r [ConsumerPropertyRegistration],
    preload_background_images: bool,
    max_running_layout_entries: usize,
    svg: SvgSettings,
    /// The network every cascade fetches style sheets through.
    network: Option<StreamNetwork<'r>>,
    /// The `@font-face` sources every layout of the stream loads, fetched
    /// once per stream, and the CSS image requests of the stream, which its
    /// layouts count with.
    shared_fetches: crate::resources::SharedFetches,
    /// What the element hook of the resources drew in earlier copies.
    drawn: std::cell::RefCell<crate::element_hooks::DrawnElements>,
    /// Whether the last layout resumed after delivered pages.
    last_resumed: std::cell::Cell<bool>,
    /// How many layouts resumed after delivered pages.
    #[cfg(test)]
    resumed: std::cell::Cell<usize>,
}

/// A network provider that fetches each style sheet once per stream.
///
/// Every checkpoint finishes the document parsed so far again, which loads
/// its external style sheets and imports. Without the cache each of those
/// loads would be fetched again and charged again to the resources' byte
/// budget. Failed fetches are not kept, so a later checkpoint retries them.
struct StreamNetwork<'r> {
    inner: crate::resources::ResourceNetworkProvider<'r>,
    bodies: std::sync::Mutex<HashMap<(url::Url, raikiri_traits::ResourceKind), FetchedResource>>,
}

impl<'r> StreamNetwork<'r> {
    fn new(inner: crate::resources::ResourceNetworkProvider<'r>) -> Self {
        Self {
            inner,
            bodies: std::sync::Mutex::new(HashMap::new()),
        }
    }
}

impl NetworkProvider for StreamNetwork<'_> {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let cacheable =
            request.method == Method::Get && matches!(request.body, raikiri_traits::Body::Empty);
        let key = (request.url.clone(), request.kind);
        if cacheable
            && let Some(body) = self
                .bodies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
        {
            return Ok(FetchOutcome::Body(body.clone()));
        }
        let outcome = self.inner.fetch_one_hop(request)?;
        if cacheable && let FetchOutcome::Body(body) = &outcome {
            self.bodies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key, body.clone());
        }
        Ok(outcome)
    }

    fn max_import_depth(&self) -> Option<u32> {
        self.inner.max_import_depth()
    }
}

/// A cascaded document and what [`Settings::cascade`] found on the way.
struct Cascaded {
    document: HtmlDocument,
    forward_dependent: bool,
    /// Hiding late fixed or absolute elements changed authored source styles.
    source_modified: bool,
    /// Warnings for the content left out.
    ignored: Vec<RenderWarning>,
}

/// Fixed positioned elements with node id `from` or more.
fn late_fixed_elements(document: &HtmlDocument, from: usize) -> Vec<usize> {
    let dom = &document.uncascaded.dom;
    (from..dom.node_count())
        .filter(|&id| {
            dom.get_node(id)
                .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
                && document.cascade.computed.get(id).is_some_and(|values| {
                    values.position == PositionValue::Fixed && values.display != DisplayValue::None
                })
        })
        .collect()
}

/// Absolutely positioned elements with node id `from` or more that have a
/// fragment on one of the first `delivered` pages of `laid_out`.
fn late_boxes_on_delivered_pages(
    document: &HtmlDocument,
    laid_out: &DocumentLayout,
    from: usize,
    delivered: u32,
) -> Vec<usize> {
    let dom = &document.uncascaded.dom;
    let mut late = Vec::new();
    for index in 0..delivered.min(laid_out.page_count()) {
        for fragment in laid_out.page_at(index as usize).fragments() {
            let id = fragment.node().0 as usize;
            if id >= from
                && dom
                    .get_node(id)
                    .is_some_and(|node| node.kind() == NodeKind::Element)
                && document
                    .cascade
                    .computed
                    .get(id)
                    .is_some_and(|values| values.position == PositionValue::Absolute)
            {
                late.push(id);
            }
        }
    }
    late.sort_unstable();
    late.dedup();
    late
}

/// The elements whose consumer property events may still change: open
/// elements with a text event, whose value can be resolved from descendants
/// that have not arrived yet.
fn open_text_event_sources(
    document: &HtmlDocument,
    traced: &[usize],
    events: &[ConsumerPropertyEvent],
) -> Vec<usize> {
    text_event_sources_among(open_html_elements(&document.uncascaded.dom, traced), events)
}

/// The nodes of the text events in `events` that are among `open`, in the
/// order of the events.
fn text_event_sources_among(open: Vec<usize>, events: &[ConsumerPropertyEvent]) -> Vec<usize> {
    // A deep stack of open elements with an event each asks one membership
    // question per event.
    let open: HashSet<usize> = open.into_iter().collect();
    events
        .iter()
        .filter(|event| matches!(event.value, ConsumerPropertyValue::Text(_)))
        .map(|event| event.node_id.0 as usize)
        .filter(|id| open.contains(id))
        .collect()
}

fn ignored_warning(id: usize, details: &str) -> RenderWarning {
    RenderWarning::new(WarningKind::StreamingContentIgnored, details.to_owned())
        .node_id(Some(NodeId(id as u64)))
}

const LATE_FIXED: &str = "a position: fixed element arrived after pages were delivered";
const LATE_ABSOLUTE: &str =
    "a position: absolute element arrived after pages were delivered and would land on one";

/// Keep element `id` from generating boxes, through its inline style so
/// that every cascade of the document sees it.
///
/// The author's inline declarations are replaced rather than extended: an
/// element without boxes needs none of them, and appending to them could
/// land the declaration inside an unterminated comment or block.
fn hide_element(dom: &mut raikiri_dom::Document, id: usize) {
    dom.set_element_inline_style(id, Some("display: none !important".into()));
}

fn assemble_resolved(
    resources: &RenderResources<'_>,
    media_context: &raikiri_style::MediaContext,
    uncascaded: UncascadedDocument,
    options: &crate::ParseOptions<'_>,
    limits: &raikiri_traits::RenderLimits,
    rules: Option<&raikiri_style::RuleTree>,
) -> Result<HtmlDocument, RenderError> {
    assemble_with_rules(
        uncascaded,
        options,
        limits,
        resources.configured_fonts(),
        resources.configured_border_width_device_scale(),
        media_context,
        rules,
    )
}

impl Settings<'_, '_> {
    /// Finish and cascade a parsed document, leaving out what a streaming
    /// layout does not apply: `<style>` elements inside `<body>`, fixed
    /// positioned elements whose node id is `late_nodes_from` or more, and
    /// the elements of `hidden`. With `forward_dependent`, also report
    /// whether the style sheets hold selectors that depend on later content.
    fn cascade(
        &self,
        mut parsed: UncascadedDocument,
        forward_dependent: bool,
        late_nodes_from: Option<usize>,
        hidden: &[usize],
        open: &[usize],
    ) -> Result<Cascaded, RenderError> {
        let mut ignored = Vec::new();
        let body_sheets = collect_body_inline_stylesheet_ids(&parsed.dom);
        let kept = parsed.stylesheet_sources.len() - body_sheets.len();
        parsed.stylesheet_sources.truncate(kept);
        ignored.extend(body_sheets.into_iter().map(|id| {
            RenderWarning::new(
                WarningKind::StreamingContentIgnored,
                "a <style> element inside <body> is not applied while streaming".to_owned(),
            )
            .node_id(Some(id))
        }));

        let network_ref = self
            .network
            .as_ref()
            .map(|provider| provider as &dyn NetworkProvider);
        let extra_stylesheets = self.resources.extra_stylesheets();
        let options = self
            .resources
            .parse_options(&extra_stylesheets, network_ref);
        let limits = self.resources.parse_limits();
        let mut uncascaded = finish_document(parsed, &options).map_err(RenderError::Parse)?;
        // An element the hook matches is drawn once its end tag has arrived;
        // until then it is laid out as it stands, and the open element holds
        // the pages after it back.
        let drew = self.resources.element_hook.is_some_and(|hook| {
            crate::element_hooks::draw_hooked_elements(
                &mut uncascaded,
                hook,
                &self.resources,
                &limits,
                &open.iter().copied().collect(),
                &mut self.drawn.borrow_mut(),
            )
        });
        // `target-counter()` shows where later content lands, and the
        // counters it reaches.
        let asked = forward_dependent;
        let forward_dependent = asked && {
            let rules = build_rule_tree(&uncascaded);
            rules.has_forward_dependent_selectors() || rules.looks_up_target_counters()
        };
        let mut document = assemble_resolved(
            &self.resources,
            &self.config.media_context,
            uncascaded,
            &options,
            &limits,
            None,
        )?;

        let late =
            late_nodes_from.map_or_else(Vec::new, |from| late_fixed_elements(&document, from));
        // The images are not source data either: a later copy draws them
        // again from its own snapshot.
        let source_modified = drew || !late.is_empty() || !hidden.is_empty();
        if source_modified {
            ignored.extend(late.iter().map(|&id| ignored_warning(id, LATE_FIXED)));
            ignored.extend(hidden.iter().map(|&id| ignored_warning(id, LATE_ABSOLUTE)));
            let all: Vec<usize> = late.iter().chain(hidden).copied().collect();
            document = self.hide_elements(document, &all)?;
        }
        // Generated content can also reach `target-counter()` through custom
        // properties that style attributes set, which no rule shows.
        let forward_dependent = forward_dependent
            || (asked && !super::targets::references(document.dom(), &document.cascade).is_empty());
        // Both passes see this exact snapshot, media context and device scale.
        // Registered properties, font loading and tighter limits can change
        // either the result or the error reported by the layout pass.
        document.reuse_stream_cascade = self.consumer_properties.is_empty()
            && document.font_faces.is_empty()
            && self.config.media_context.media_type() == raikiri_style::MediaType::Print
            && self.config.limits.cascade_limits() == limits.cascade_limits()
            && self.config.limits.rule_tree_limits() == limits.rule_tree_limits()
            && document.cascade.viewport_independent();
        Ok(Cascaded {
            document,
            forward_dependent,
            source_modified,
            ignored,
        })
    }

    fn assemble_table_window(
        &self,
        shell: UncascadedDocument,
    ) -> Result<HtmlDocument, RenderError> {
        let network = self.network.as_ref().map(|net| net as &dyn NetworkProvider);
        let extra = self.resources.extra_stylesheets();
        let options = self.resources.parse_options(&extra, network);
        assemble_resolved(
            &self.resources,
            &self.config.media_context,
            shell,
            &options,
            &self.resources.parse_limits(),
            None,
        )
    }

    fn layout_table_window(
        &self,
        shell: UncascadedDocument,
    ) -> Result<(HtmlDocument, LayoutStatus, bool), RenderError> {
        let document = self.assemble_table_window(shell)?;
        let (status, events) = self
            .try_layout(&document, None)?
            .expect("layout without a resume point");
        Ok((document, status, !events.is_empty()))
    }

    /// Re-cascade `document` with the elements `ids` generating no boxes.
    fn hide_elements(
        &self,
        document: HtmlDocument,
        ids: &[usize],
    ) -> Result<HtmlDocument, RenderError> {
        let network_ref = self
            .network
            .as_ref()
            .map(|provider| provider as &dyn NetworkProvider);
        let extra_stylesheets = self.resources.extra_stylesheets();
        let options = self
            .resources
            .parse_options(&extra_stylesheets, network_ref);
        let limits = self.resources.parse_limits();
        let mut uncascaded = document.uncascaded;
        for &id in ids {
            hide_element(&mut uncascaded.dom, id);
        }
        assemble_resolved(
            &self.resources,
            &self.config.media_context,
            uncascaded,
            &options,
            &limits,
            None,
        )
    }

    /// The elements that the last layout of `document`, given `resume`,
    /// left out: none unless it resumed.
    fn left_out(&self, document: &HtmlDocument, resume: Option<&ResumePoint>) -> LeftOut {
        let dom = &document.uncascaded.dom;
        match resume.filter(|_| self.last_resumed.get()) {
            Some(resume) => LeftOut(inside_subtrees(dom, &resume.skipped)),
            None => LeftOut(Vec::new()),
        }
    }

    /// Lay `document` out, resuming at `resume` when it can, and leaving out
    /// the absolutely positioned elements with node id `late_nodes_from` or
    /// more that land on one of the first `delivered` pages; those are added
    /// to `hidden` and reported in the document's warnings. Returns `None`
    /// when the abort signal fires.
    fn layout_without_late_boxes(
        &self,
        mut document: HtmlDocument,
        late_nodes_from: Option<usize>,
        delivered: u32,
        hidden: &mut Vec<usize>,
        resume: Option<&ResumePoint>,
    ) -> Result<Option<LaidOut>, RenderError> {
        let Some((laid_out, events)) = self.run_layout(&document, resume)? else {
            return Ok(None);
        };
        let late = late_nodes_from.map_or_else(Vec::new, |from| {
            late_boxes_on_delivered_pages(&document, &laid_out, from, delivered)
        });
        if late.is_empty() {
            return Ok(Some((document, laid_out, events)));
        }
        drop(laid_out);
        #[cfg(feature = "rendering-diagnostics")]
        crate::rendering_diagnostics::record(|work| work.retries.late_boxes += 1);
        hidden.extend(&late);
        document = self.hide_elements(document, &late)?;
        document
            .uncascaded
            .warnings
            .extend(late.iter().map(|&id| ignored_warning(id, LATE_ABSOLUTE)));
        Ok(self
            .run_layout(&document, resume)?
            .map(|(laid_out, events)| (document, laid_out, events)))
    }

    /// Lay `document` out, resuming at `resume` when it can, and collecting
    /// its consumer property events. Returns `None` when the abort signal
    /// fires.
    fn run_layout(
        &self,
        document: &HtmlDocument,
        resume: Option<&ResumePoint>,
    ) -> Result<Option<(DocumentLayout, Vec<ConsumerPropertyEvent>)>, RenderError> {
        #[cfg(feature = "streaming-diagnostics")]
        if resume.is_some() {
            self.diagnostics.update(|mut stats| {
                stats.resume_attempts += 1;
                stats
            });
        }
        if let Some(resume) = resume
            && let Some((status, events)) = self.try_layout(document, Some(resume))?
        {
            self.last_resumed.set(true);
            #[cfg(feature = "streaming-diagnostics")]
            self.diagnostics.update(|mut stats| {
                stats.resumed_layouts += 1;
                stats
            });
            #[cfg(test)]
            self.resumed.set(self.resumed.get() + 1);
            return Ok(completed(status, events));
        }
        #[cfg(feature = "rendering-diagnostics")]
        if resume.is_some() {
            crate::rendering_diagnostics::record(|work| work.retries.resume_rejected += 1);
        }
        self.last_resumed.set(false);
        let (status, events) = self
            .try_layout(document, None)?
            .expect("a layout without a resume point always runs");
        Ok(completed(status, events))
    }

    /// One layout of `document` with the consumer property events it
    /// collected, resuming at `resume` when given. `None` means it could not
    /// resume there.
    fn try_layout(
        &self,
        document: &HtmlDocument,
        resume: Option<&ResumePoint>,
    ) -> Result<Option<(LayoutStatus, Vec<ConsumerPropertyEvent>)>, RenderError> {
        let mut events = Vec::new();
        let mut collect = |event| {
            events.push(event);
            Ok(())
        };
        let mut layout_options = LayoutOptions::new()
            .stream_resources(&self.resources)
            .shared_fetches(&self.shared_fetches)
            .preload_background_images(self.preload_background_images)
            .max_running_layout_entries(self.max_running_layout_entries);
        layout_options.svg = self.svg;
        if !self.consumer_properties.is_empty() {
            layout_options =
                layout_options.consumer_properties(self.consumer_properties, &mut collect);
        }
        let status = layout_resumed(
            document,
            self.defaults.clone(),
            self.config.clone(),
            layout_options,
            resume,
        )?;
        Ok(status.map(|status| (status, events)))
    }
}

/// The layout of a completed run with its events; `None` when the abort
/// signal fired.
fn completed(
    status: LayoutStatus,
    events: Vec<ConsumerPropertyEvent>,
) -> Option<(DocumentLayout, Vec<ConsumerPropertyEvent>)> {
    match status {
        LayoutStatus::Completed(laid_out) => Some((laid_out, events)),
        LayoutStatus::Aborted => None,
    }
}

/// A document with its layout and consumer property events.
type LaidOut = (HtmlDocument, DocumentLayout, Vec<ConsumerPropertyEvent>);

enum Failure {
    None,
    Reported,
    Pending(RenderError),
}

/// The parser a stream feeds, by document syntax.
enum StreamInput {
    Html(Utf8Feed<HtmlDocumentParser>),
    Xhtml(Utf8Feed<XhtmlParser>),
}

impl StreamInput {
    fn feed(&mut self, bytes: &[u8]) -> Result<(), ParseError> {
        match self {
            Self::Html(feed) => feed.feed(bytes),
            Self::Xhtml(feed) => feed.feed(bytes),
        }
    }

    /// The sink the parser builds the document in.
    fn sink(&self) -> &RaikiriTreeSink {
        match self {
            Self::Html(feed) => &feed.parser().parser().parser().tokenizer.sink.sink,
            Self::Xhtml(feed) => &feed.parser().parser().parser().tokenizer.sink.sink,
        }
    }

    /// The element handles the tree builder holds, in the order
    /// [`traced_handles`] reports them.
    fn traced_handles(&self) -> Vec<usize> {
        #[cfg(test)]
        self.sink().traced_handle_calls.update(|calls| calls + 1);
        match self {
            Self::Html(feed) => traced_handles(&feed.parser().parser().parser().tokenizer.sink),
            Self::Xhtml(feed) => {
                traced_xml_handles(&feed.parser().parser().parser().tokenizer.sink)
            }
        }
    }

    /// The parser limit the parse went past, with its value and the count
    /// over it: the HTML open-element limit or the attribute limit. An XHTML
    /// parse counts its depth in the sink instead.
    fn parser_limit_error(&self) -> Option<(LimitKind, u64, u64)> {
        match self {
            Self::Html(feed) => feed.parser().exceeded_limit(),
            Self::Xhtml(feed) => feed
                .parser()
                .parser()
                .limit_error()
                .map(|(limit, actual)| (LimitKind::AttributePairs, limit, actual)),
        }
    }

    fn finish(self) -> Result<UncascadedDocument, ParseError> {
        match self {
            Self::Html(feed) => feed.finish(),
            Self::Xhtml(feed) => feed.finish(),
        }
    }
}

/// Whether `dom` holds an element a layout could take for the body: a `body`
/// or `frameset` element in any namespace, as a superset of what layout
/// accepts.
fn may_have_body(dom: &raikiri_dom::Document) -> bool {
    dom.preorder(dom.root_index()).any(|id| {
        dom.get_node(id)
            .and_then(|node| node.tag_name())
            .is_some_and(|tag| {
                tag.eq_ignore_ascii_case("body") || tag.eq_ignore_ascii_case("frameset")
            })
    })
}

/// The error for a budget that `input`'s parse went past, if one was.
fn parse_limit_error(input: &StreamInput) -> Option<RenderError> {
    let sink = input.sink();
    if let Some((limit, actual)) = sink.dom_node_limit_error() {
        return Some(RenderError::LimitExceeded {
            kind: LimitKind::DomNodes,
            limit,
            actual,
        });
    }
    sink.open_depth_limit_error()
        .map(|(limit, actual)| (LimitKind::DomDepth, limit, actual))
        .or_else(|| input.parser_limit_error())
        .map(|(kind, limit, actual)| RenderError::LimitExceeded {
            kind,
            limit,
            actual,
        })
}

impl<'r, 'a, S: PageSink> StreamingLayout<'r, 'a, S> {
    /// Start a layout of an HTML document that uses `resources` for parsing
    /// and layout and delivers pages to `sink`.
    ///
    /// Elements nested past about 512 levels, `<template>` contents
    /// included, stop the layout with [`LimitKind::DomDepth`], and tags with
    /// more than 2^30 attribute pairs with [`LimitKind::AttributePairs`], as
    /// they stop [`crate::parse_html_with_resources`].
    pub fn new(
        resources: &'r RenderResources<'a>,
        defaults: PageDefaults,
        config: LayoutConfig,
        sink: S,
    ) -> Self {
        let parse_limits = resources.parse_limits();
        let tree = RaikiriTreeSink::with_limits(
            parse_limits.max_parse_warnings,
            parse_limits.max_dom_nodes,
        );
        let input = StreamInput::Html(Utf8Feed::new(html_document_parser(tree)));
        Self::with_input(resources, defaults, config, sink, input)
    }

    /// Start a layout of an XHTML document, parsed as XML as
    /// [`crate::parse_xhtml`] parses it, that uses `resources` for parsing
    /// and layout and delivers pages to `sink`.
    ///
    /// The syntax is the caller's choice: a document served as
    /// `application/xhtml+xml` takes this constructor, and one served as
    /// `text/html` takes [`StreamingLayout::new`] whatever its markup looks
    /// like. The input is read as [`crate::parse_xhtml`] reads it, so malformed
    /// markup is repaired and recorded as a parse warning, the DOCTYPE's
    /// internal subset is ignored, and elements nested deeper than 256 levels
    /// stop the layout with [`LimitKind::DomDepth`], as tags with more than
    /// 2^30 attribute pairs stop it with [`LimitKind::AttributePairs`].
    /// Everything else about
    /// [`StreamingLayout`] holds for XHTML as it does for HTML, and the pages
    /// are those of a batch layout of the document parsed by
    /// [`crate::parse_xhtml`].
    pub fn new_xhtml(
        resources: &'r RenderResources<'a>,
        defaults: PageDefaults,
        config: LayoutConfig,
        sink: S,
    ) -> Self {
        let tree = xhtml_sink(&resources.parse_limits());
        let input = StreamInput::Xhtml(Utf8Feed::new(xhtml_parser(tree)));
        Self::with_input(resources, defaults, config, sink, input)
    }

    fn with_input(
        resources: &'r RenderResources<'a>,
        defaults: PageDefaults,
        config: LayoutConfig,
        sink: S,
        input: StreamInput,
    ) -> Self {
        let resources = resources.for_operation();
        let network = resources.network_adapter().map(StreamNetwork::new);
        Self {
            recycled_snapshot: None,
            settings: Settings {
                #[cfg(feature = "streaming-diagnostics")]
                diagnostics: std::cell::Cell::new(StreamingDiagnostics::default()),
                resources,
                defaults,
                config,
                consumer_properties: &[],
                preload_background_images: true,
                max_running_layout_entries: 128,
                svg: SvgSettings::default(),
                network,
                shared_fetches: crate::resources::SharedFetches::default(),
                drawn: Default::default(),
                last_resumed: std::cell::Cell::new(false),
                #[cfg(test)]
                resumed: std::cell::Cell::new(0),
            },
            sink,
            feed_started: false,
            table_prefix: matches!(input, StreamInput::Html(_)).then(Vec::new),
            table_input: None,
            input,
            input_bytes: 0,
            unchecked_bytes: 0,
            checkpoint_bytes: CHECKPOINT_BYTES,
            resume_interval: 0,
            parsed_bytes: 0,
            cascaded_bytes: 0,
            no_final_pages: false,
            #[cfg(test)]
            cascades: 0,
            progress: Progress::default(),
            aborted: false,
            failure: Failure::None,
        }
    }

    #[cfg(test)]
    fn checkpoint_bytes(mut self, bytes: usize) -> Self {
        self.checkpoint_bytes = bytes;
        self
    }

    /// Register consumer-owned properties. Their resolved values reach the
    /// sink with the page that holds each element's first fragment.
    pub fn consumer_properties(
        mut self,
        registrations: &'r [ConsumerPropertyRegistration],
    ) -> Self {
        self.settings.consumer_properties = registrations;
        self
    }

    /// Set [`LayoutOptions::max_running_layout_entries`] for each backing
    /// document layout/window, not cumulatively for the stream lifetime.
    /// Defaults to 128. Owned layouts in the stream summary are independent.
    pub fn max_running_layout_entries(mut self, limit: usize) -> Self {
        self.settings.max_running_layout_entries = limit;
        self
    }

    /// Whether to fetch and decode CSS background images during layout.
    /// Defaults to `true`.
    pub fn preload_background_images(mut self, enabled: bool) -> Self {
        self.settings.preload_background_images = enabled;
        self
    }

    /// The rendering of an SVG picture whose element declares none, as
    /// [`LayoutOptions::svg_rendering`] sets it for a whole-document layout.
    /// Defaults to [`SvgRendering::Vector`].
    pub fn svg_rendering(mut self, rendering: SvgRendering) -> Self {
        self.settings.svg.rendering = rendering;
        self
    }

    /// Device pixels per CSS pixel for an SVG drawn as pixels, as
    /// [`LayoutOptions::svg_raster_scale`] sets it. Defaults to `1`.
    pub fn svg_raster_scale(mut self, scale: f32) -> Self {
        self.settings.svg = self.settings.svg.with_raster_scale(scale);
        self
    }

    /// Parse the next piece of the document, and deliver the pages that
    /// became final when a checkpoint is due. Calling this method before the
    /// first nonempty write enables table probing for HTML, even with an empty
    /// first chunk. Later writes continue the same input stream.
    ///
    /// A character may be split across calls. After an error the layout
    /// cannot continue: later calls and [`StreamingLayout::finish`] return
    /// [`RenderError::Configuration`].
    ///
    /// # Errors
    ///
    /// - `RenderError::Parse(ParseError::Encoding)`: the input is not UTF-8.
    /// - `RenderError::LimitExceeded { kind: LimitKind::InputBytes, .. }`:
    ///   more input than the configured input byte cap.
    /// - `RenderError::LimitExceeded { kind: LimitKind::DomNodes, .. }`,
    ///   `{ kind: LimitKind::DomDepth, .. }`, or
    ///   `{ kind: LimitKind::AttributePairs, .. }`: the parse went past the
    ///   DOM node budget, nested elements past the parser's depth limit, or
    ///   gave its tags more attribute pairs than the parser's limit.
    /// - The cascade and layout errors of [`layout`](super::layout) at a
    ///   checkpoint, and [`RenderError::Io`] when the sink fails.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), RenderError> {
        if !matches!(self.failure, Failure::None) {
            return Err(failed_earlier());
        }
        self.feed_started = true;
        let result = self.feed_selecting_table(bytes);
        if result.is_err() {
            self.failure = Failure::Reported;
        }
        result
    }

    /// Try to deliver final pages before waiting for more input.
    ///
    /// This does not end the input, close open elements or commit tentative
    /// table pages. A possible streaming table keeps its regular selection
    /// window. Only request this at producer pauses, since laying out a
    /// growing document after every small write can be expensive.
    ///
    /// # Errors
    ///
    /// Returns the layout and sink errors of [`Self::feed`]. After an error,
    /// the stream cannot continue.
    pub fn flush_pages(&mut self) -> Result<(), RenderError> {
        if !matches!(self.failure, Failure::None) {
            return Err(failed_earlier());
        }
        if self.aborted
            || self.no_final_pages
            || self.table_input.is_some()
            || self.parsed_bytes == self.cascaded_bytes
            || self
                .table_prefix
                .as_ref()
                .is_some_and(|p| p.windows(6).any(|w| w.eq_ignore_ascii_case(b"<table")))
        {
            return Ok(());
        }
        let result = self.checkpoint();
        if result.is_err() {
            self.failure = Failure::Reported;
        } else if self.progress.delivered != 0 {
            // Table selection replaces the parser. Never replay a prefix
            // after the sink has received a final page.
            self.table_prefix = None;
        }
        result
    }

    fn feed_selecting_table(&mut self, mut bytes: &[u8]) -> Result<(), RenderError> {
        if self.checkpoint_bytes != CHECKPOINT_BYTES {
            self.table_prefix = None;
        }
        // Split at the same byte even if a single feed spans both the
        // initial layout and table selection. Keep the regular 64 KiB
        // boundary by leaving unchecked_bytes intact.
        if let Some(prefix) = &mut self.table_prefix
            && prefix.len() < EARLY_HTML_BYTES
            && bytes.len() >= EARLY_HTML_BYTES - prefix.len()
        {
            let (first, rest) = bytes.split_at(EARLY_HTML_BYTES - prefix.len());
            prefix.extend_from_slice(first);
            self.feed_unchecked(first)?;
            bytes = rest;
            self.flush_pages()?;
        }
        if let Some(prefix) = &mut self.table_prefix {
            let take = bytes.len().min(CHECKPOINT_BYTES - prefix.len());
            prefix.extend_from_slice(&bytes[..take]);
            if prefix.len() == CHECKPOINT_BYTES {
                self.select_table_prefix(128)?;
                if self.table_input.is_some() {
                    bytes = &bytes[take..];
                }
            }
        }
        if let Some(input) = &mut self.table_input {
            if !input.feed(bytes)? {
                let input = self.table_input.take().expect("active table parser");
                self.replay_table(input.into_replay().map_err(RenderError::Io)?, false)?;
            }
            return Ok(());
        }
        self.feed_unchecked(bytes)
    }

    fn select_table_prefix(&mut self, min_rows: usize) -> Result<(), RenderError> {
        let Some(prefix) = self.table_prefix.take() else {
            return Ok(());
        };
        if prefix.len() < min_rows * b"<tr>".len() {
            return Ok(());
        }
        // The byte scan is only a cost heuristic. The parsed tree and
        // styles determine whether this table can actually be streamed.
        if prefix
            .windows(3)
            .filter(|tag| tag.eq_ignore_ascii_case(b"<tr"))
            .take(min_rows)
            .count()
            == min_rows
        {
            let limits = self.settings.resources.parse_limits();
            if let Ok(mut probe) = crate::sink::row_store::TableInput::new(&limits)
                && probe.feed(&prefix)?
                && probe.recorded_rows() >= min_rows
            {
                #[cfg(feature = "streaming-diagnostics")]
                self.settings.diagnostics.update(|mut stats| {
                    stats.table_inputs += 1;
                    stats
                });
                self.table_input = Some(probe);
                self.input = StreamInput::Html(Utf8Feed::new(html_document_parser(
                    RaikiriTreeSink::with_limits(limits.max_parse_warnings, limits.max_dom_nodes),
                )));
                self.input_bytes = 0;
                self.parsed_bytes = 0;
                self.cascaded_bytes = 0;
                self.unchecked_bytes = 0;
            }
        }
        Ok(())
    }

    /// Before replaying a table at EOF, see whether the first rows already
    /// hold back the first page. Use the same watch as a regular checkpoint,
    /// without delivering pages or committing progress from the prefix.
    fn watch_replayed_table(&mut self) {
        if self
            .settings
            .config
            .signal
            .as_ref()
            .is_some_and(|s| s.is_aborted())
        {
            return;
        }
        let traced = self.input.traced_handles();
        // This copy is never recycled. Only a regular checkpoint needs
        // to start tracking the changes since its snapshot.
        let parsed = self.input.sink().snapshot();
        #[cfg(feature = "streaming-diagnostics")]
        self.record_snapshot(parsed.dom.node_count(), parsed.dom.node_count());
        let Some(table) = open_html_elements(&parsed.dom, &traced)
            .into_iter()
            .find(|&id| parsed.dom.get_node(id).and_then(|node| node.tag_name()) == Some("table"))
        else {
            return;
        };
        // An incomplete prefix may fail even though the regular checkpoint
        // succeeds. Keep the latter responsible for reporting errors.
        let Ok(Cascaded {
            document,
            forward_dependent,
            ..
        }) = self.settings.cascade(parsed, true, None, &[], &traced)
        else {
            return;
        };
        let dom = &document.uncascaded.dom;
        let cascade = &document.cascade;
        if !cascade
            .computed
            .get(table)
            .is_some_and(|v| v.display == DisplayValue::Table)
            || stable_frontier(dom, cascade, &traced, forward_dependent) != Frontier::At(table)
        {
            return;
        }
        // A fragment at the frontier on page zero makes the final page
        // count zero, even if more sources hold content back.
        if let Ok(Some((layout, _))) = self.settings.run_layout(&document, None)
            && layout.pages().next().is_some_and(|page| {
                page.fragments()
                    .any(|fragment| fragment.node().0 as usize == table)
            })
        {
            self.input.sink().watch_subtree(table);
        }
    }

    fn replay_table(
        &mut self,
        mut file: std::fs::File,
        probe_first_page: bool,
    ) -> Result<(), RenderError> {
        let mut chunk = [0; 8192];
        if probe_first_page && !self.no_final_pages {
            // Probe once near the start of the body. Keep the regular
            // checkpoint at the same byte even after a long head.
            let prefix = &mut chunk[..EARLY_HTML_BYTES];
            for _ in 1..CHECKPOINT_BYTES / EARLY_HTML_BYTES {
                file.read_exact(prefix).map_err(RenderError::Io)?;
                self.feed_unchecked(prefix)?;
                if self.input.sink().has_created_body_candidate() {
                    self.watch_replayed_table();
                    break;
                }
            }
        }
        loop {
            let count = file.read(&mut chunk).map_err(RenderError::Io)?;
            if count == 0 {
                return Ok(());
            }
            self.feed_unchecked(&chunk[..count])?;
        }
    }

    fn feed_unchecked(&mut self, bytes: &[u8]) -> Result<(), RenderError> {
        self.input_bytes = self.input_bytes.saturating_add(bytes.len() as u64);
        if let Some(cap) = self.settings.resources.parse_limits().max_input_bytes
            && self.input_bytes > cap
        {
            return Err(RenderError::LimitExceeded {
                kind: LimitKind::InputBytes,
                limit: cap,
                actual: self.input_bytes,
            });
        }
        // Split the input at checkpoint boundaries, so that checkpoints follow
        // the input however the caller chunks it.
        let mut rest = bytes;
        while !rest.is_empty() {
            if self.no_final_pages
                && !self.aborted
                && self
                    .settings
                    .config
                    .signal
                    .as_ref()
                    .is_some_and(|signal| signal.is_aborted())
            {
                self.aborted = true;
            }
            let checkpoints = !self.aborted && !self.no_final_pages;
            let interval = self.checkpoint_interval();
            let room = if checkpoints {
                interval.saturating_sub(self.unchecked_bytes).max(1)
            } else {
                CHECKPOINT_BYTES
            };
            let (piece, tail) = rest.split_at(room.min(rest.len()));
            rest = tail;
            self.input.feed(piece).map_err(RenderError::from)?;
            self.parsed_bytes += piece.len() as u64;
            if let Some(error) = parse_limit_error(&self.input) {
                return Err(error);
            }
            if !checkpoints {
                continue;
            }
            self.unchecked_bytes += piece.len();
            if self.unchecked_bytes >= interval {
                self.unchecked_bytes = 0;
                self.checkpoint()?;
            }
        }
        Ok(())
    }

    /// The delivery estimate can extend the interval but never shorten
    /// the geometric growth required by [`CHECKPOINT_GROWTH_DIVISOR`].
    fn checkpoint_interval(&self) -> usize {
        let base = self.resume_interval.clamp(
            self.checkpoint_bytes,
            self.checkpoint_bytes.saturating_mul(2),
        );
        let grown = self.cascaded_bytes / CHECKPOINT_GROWTH_DIVISOR;
        base.max(usize::try_from(grown).unwrap_or(usize::MAX))
    }

    #[cfg(feature = "streaming-diagnostics")]
    fn record_snapshot(&self, nodes: usize, copied: usize) {
        self.settings.diagnostics.update(|mut stats| {
            stats.snapshot_calls += 1;
            stats.snapshot_nodes += nodes as u64;
            stats.snapshot_copied_nodes += copied as u64;
            stats
        });
    }

    /// Lay out the document parsed so far and deliver its final pages.
    fn checkpoint(&mut self) -> Result<(), RenderError> {
        self.resume_interval = 0;
        // A fired signal stops the stream before any more work, also when
        // this checkpoint would deliver nothing.
        if self
            .settings
            .config
            .signal
            .as_ref()
            .is_some_and(|signal| signal.is_aborted())
        {
            self.aborted = true;
            return Ok(());
        }
        // No page can be final before a body candidate exists. Avoid tracing
        // and cloning a growing head; the reachable-body check below still
        // rejects detached candidates and other conservative false positives.
        if !self.input.sink().has_created_body_candidate() {
            return Ok(());
        }
        let traced = self.input.traced_handles();
        // The last layout delivered no new page, and its frontier was an open
        // element that is still open, while the input since then has only
        // added to that element's subtree. Everything before the frontier
        // lays out as it did, so this layout would deliver no page either:
        // skip it, and the snapshot and cascade before it. An open table
        // holds the frontier this way while its rows arrive, and laying out
        // the growing table at every checkpoint would cost the square of its
        // length.
        //
        // One page can arrive later than a layout would deliver it: the
        // element's first box can move to the next page as its content grows
        // (a table's first row widens with the rows after it), which leaves
        // the page before it holding only final content. That page is then
        // delivered once the element closes, or at the end of the input.
        if let Some(root) = self.input.sink().only_watched_subtree_changed()
            && traced.contains(&root)
        {
            return Ok(());
        }
        self.input.sink().stop_watching_subtree();
        // `feed_unchecked` has just checked the parse budgets, and a snapshot
        // allocates no node of the parse, so they hold here.
        let (parsed, _copied) = self
            .input
            .sink()
            .snapshot_reusing(self.recycled_snapshot.take());
        #[cfg(feature = "streaming-diagnostics")]
        self.record_snapshot(parsed.dom.node_count(), _copied);
        // The snapshot copies the whole document: space the next one out
        // as for a cascade.
        let previous_bytes = self.cascaded_bytes;
        let interval = self.parsed_bytes - previous_bytes;
        self.cascaded_bytes = self.parsed_bytes;
        // Layout needs a body to lay out. Until it starts, in a long head for
        // one, no page can be final.
        if !may_have_body(&parsed.dom) {
            self.recycled_snapshot = Some(parsed.dom);
            return Ok(());
        }
        #[cfg(test)]
        {
            self.cascades += 1;
        }
        let Cascaded {
            document,
            forward_dependent,
            source_modified,
            ..
        } = self.settings.cascade(
            parsed,
            true,
            self.progress.late_nodes_from,
            &self.progress.hidden_late,
            &traced,
        )?;
        let frontier = stable_frontier(
            &document.uncascaded.dom,
            &document.cascade,
            &traced,
            forward_dependent,
        );
        if forward_dependent {
            // Style sheets are only ever added to while the input grows, so
            // these selectors stay, and every later checkpoint would cascade
            // the whole document to deliver nothing.
            self.no_final_pages = true;
        }
        if frontier == Frontier::At(document.uncascaded.dom.root_index()) {
            // No later checkpoint reuses the snapshot once they stop.
            if !source_modified && !self.no_final_pages {
                self.recycled_snapshot = Some(document.uncascaded.dom);
            }
            return Ok(());
        }
        #[cfg(feature = "rendering-diagnostics")]
        {
            self.progress.history.bytes = self.parsed_bytes;
        }
        let Some((document, laid_out, events)) = self.progress.lay_out(&self.settings, document)?
        else {
            self.aborted = true;
            return Ok(());
        };
        let held = open_text_event_sources(&document, &traced, &events);
        let final_pages = final_page_count(
            &document.uncascaded.dom,
            &document.cascade,
            frontier,
            &held,
            &laid_out,
        );
        let signal = self.settings.config.signal.clone();
        let (mut by_page, _) = events_by_first_page(&laid_out, events);
        let from = self.progress.delivered;
        let delivery = deliver(
            &mut self.sink,
            &laid_out,
            &mut by_page,
            &mut self.progress.delivered,
            final_pages,
            Some(page_count_placeholder(&self.settings.config)),
            signal.as_ref(),
        );
        self.record_delivered(&laid_out, from);
        if delivery? == Delivery::Aborted {
            self.aborted = true;
        }
        // Watch the frontier element while no page is final: see above.
        if self.progress.delivered == from
            && let Frontier::At(frontier) = frontier
            && open_html_elements(&document.uncascaded.dom, &traced).contains(&frontier)
        {
            self.input.sink().watch_subtree(frontier);
        }
        // A page start found in this layout lets the next one leave more
        // out; a start found earlier stays valid when this one has none.
        if let Some(point) = resume_point(
            &document,
            &laid_out,
            self.progress.delivered,
            &self.progress.page_names,
        ) {
            if self.settings.last_resumed.get() {
                self.resume_interval =
                    next_resume_interval(previous_bytes, from, interval, self.progress.delivered);
            }
            self.progress.resume = Some(point);
        }
        if self.progress.delivered > 0 && self.progress.late_nodes_from.is_none() {
            self.progress.late_nodes_from = Some(document.uncascaded.dom.node_count());
            self.input.sink().freeze_root_attributes();
        }
        // Both the cascade and the layout retry can hide late content. Its
        // replacement inline styles must never become canonical source data.
        if !source_modified && self.progress.hidden_late.is_empty() {
            self.recycled_snapshot = Some(document.uncascaded.dom);
        }
        Ok(())
    }

    /// Remember what later layouts need of pages `from..self.progress.delivered` of
    /// `laid_out`, which were just delivered: their names, the nodes they
    /// show and the anchors on them.
    fn record_delivered(&mut self, laid_out: &DocumentLayout, from: u32) {
        for index in from..self.progress.delivered {
            let page = laid_out.page_at(index as usize);
            self.progress
                .page_names
                .push(page.name().map(str::to_owned));
            self.progress
                .delivered_nodes
                .extend(page.fragments().map(|fragment| fragment.node()));
        }
        self.progress
            .delivered_anchors
            .insert_missing(laid_out.anchors(), self.progress.delivered);
    }

    /// End the input, lay the document out, and deliver the remaining pages
    /// and the summary to the sink.
    ///
    /// # Errors
    ///
    /// Returns the parse, limit, cascade and layout errors of
    /// [`crate::parse_html_with_resources`] and [`layout`](super::layout), an
    /// input error kept from [`std::io::Write`], and [`RenderError::Io`] when
    /// the sink fails.
    pub fn finish(mut self) -> Result<StreamStatus<S::Output>, RenderError> {
        match self.failure {
            Failure::None => {}
            Failure::Reported => return Err(failed_earlier()),
            Failure::Pending(error) => return Err(error),
        }
        if self.aborted {
            return Ok(StreamStatus::Aborted);
        }
        // A compact table can span several windows before the first checkpoint.
        // At EOF the row count is final, so skip tables that fit in one window.
        // A table selected during feed has a full checkpoint of replay
        // bytes. A table first selected here is shorter than that.
        let full_prefix = self.table_input.is_some();
        self.select_table_prefix(TABLE_WINDOW_ROWS + 1)?;
        if let Some(input) = self.table_input.take() {
            let extra = self.settings.resources.extra_stylesheets();
            let network = self
                .settings
                .network
                .as_ref()
                .map(|net| net as &dyn NetworkProvider);
            let options = self.settings.resources.parse_options(&extra, network);
            let (windows, replay) = input.finish_windows(&options)?;
            if let Some(mut windows) = windows {
                #[cfg(feature = "streaming-diagnostics")]
                self.settings.diagnostics.update(|mut stats| {
                    stats.table_structures += 1;
                    stats
                });
                let status = stream_table_windows(
                    &self.settings,
                    &mut windows,
                    std::num::NonZeroUsize::new(TABLE_WINDOW_ROWS).unwrap(),
                    &mut self.sink,
                );
                match status {
                    Err(RenderError::Layout(raikiri_traits::LayoutError::Aborted))
                    | Ok(StreamStatus::Aborted) => return Ok(StreamStatus::Aborted),
                    Ok(StreamStatus::Completed(Some(page_count))) => {
                        #[cfg(feature = "streaming-diagnostics")]
                        self.settings.diagnostics.update(|mut stats| {
                            stats.table_window_pages = page_count;
                            stats
                        });
                        let summary = StreamSummary {
                            #[cfg(feature = "streaming-diagnostics")]
                            diagnostics: self.settings.diagnostics.get(),
                            page_count,
                            anchors: AnchorIndex::default(),
                            warnings: Vec::new(),
                            unplaced_events: Vec::new(),
                            page_count_margin_boxes: Vec::new(),
                            page_count_running_elements: Vec::new(),
                            page_count_running_layouts: Vec::new(),
                        };
                        return self
                            .sink
                            .finish(summary)
                            .map(StreamStatus::Completed)
                            .map_err(RenderError::Io);
                    }
                    Err(error) => return Err(error),
                    Ok(StreamStatus::Completed(None)) => {}
                }
            }
            self.replay_table(replay, full_prefix)?;
        }
        #[cfg(feature = "rendering-diagnostics")]
        {
            self.progress.history.bytes = self.parsed_bytes;
        }
        let Self {
            recycled_snapshot,
            settings,
            input,
            mut sink,
            mut progress,
            ..
        } = self;
        drop(recycled_snapshot);
        let node_limit = settings.resources.parse_limits().max_dom_nodes;
        let node_limit_signal = input.sink().dom_node_limit_signal();
        let parsed = input.finish().map_err(RenderError::Parse)?;
        #[cfg(feature = "streaming-diagnostics")]
        settings.diagnostics.update(|mut stats| {
            stats.parser_nodes = parsed.dom.node_count() as u64;
            stats
        });
        if let Some(actual) = node_limit_signal.get() {
            return Err(RenderError::LimitExceeded {
                kind: LimitKind::DomNodes,
                limit: node_limit.unwrap_or_else(|| actual.saturating_sub(1)),
                actual,
            });
        }
        let Cascaded {
            mut document,
            mut ignored,
            ..
        } = settings.cascade(
            parsed,
            false,
            progress.late_nodes_from,
            &progress.hidden_late,
            &[],
        )?;
        document.uncascaded.warnings.append(&mut ignored);
        let Some((document, laid_out, events)) = progress.lay_out(&settings, document)? else {
            return Ok(StreamStatus::Aborted);
        };
        drop(document);
        let mut delivered = progress.delivered;
        let signal = settings.config.signal.clone();
        let (mut by_page, unplaced_events) = events_by_first_page(&laid_out, events);
        let Some((
            page_count_margin_boxes,
            page_count_running_elements,
            page_count_running_layouts,
        )) = page_count_margin_boxes(&laid_out, delivered, signal.as_ref(), |page, boxes| {
            sink.page_count_margins(page, boxes)
        })?
        else {
            return Ok(StreamStatus::Aborted);
        };
        let delivery = deliver(
            &mut sink,
            &laid_out,
            &mut by_page,
            &mut delivered,
            laid_out.page_count(),
            None,
            signal.as_ref(),
        )?;
        // The sink can fire the signal while handling the last page.
        if delivery == Delivery::Aborted || signal.is_some_and(|signal| signal.is_aborted()) {
            return Ok(StreamStatus::Aborted);
        }
        let page_count = laid_out.page_count();
        let DocumentLayout {
            mut out, anchors, ..
        } = laid_out;
        let mut all_anchors = progress.delivered_anchors;
        all_anchors.insert_missing(&anchors, u32::MAX);
        // The warnings of this layout come first, as in a batch layout. A
        // resumed layout leaves out the content of delivered pages, whose
        // warnings only earlier layouts reported.
        let mut warnings = std::mem::take(&mut out.warnings);
        if settings.last_resumed.get() {
            let missing = progress.earlier_warnings.missing_from(&warnings);
            warnings.extend(missing);
        }
        let summary = StreamSummary {
            #[cfg(feature = "streaming-diagnostics")]
            diagnostics: settings.diagnostics.get(),
            page_count,
            anchors: all_anchors,
            warnings,
            unplaced_events,
            page_count_margin_boxes,
            page_count_running_elements,
            page_count_running_layouts,
        };
        sink.finish(summary)
            .map(StreamStatus::Completed)
            .map_err(RenderError::Io)
    }
}

impl<S: PageSink> Write for StreamingLayout<'_, '_, S> {
    /// Feed `buf`. An input error is reported as an
    /// [`std::io::ErrorKind::Other`] error here and returned unchanged by
    /// [`StreamingLayout::finish`].
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !matches!(self.failure, Failure::None) {
            return Err(std::io::Error::other(failed_earlier().to_string()));
        }
        // A write-only stream uses the regular parser. Once feed starts probing,
        // the probe must see every later byte, including bytes supplied by Write.
        if !buf.is_empty() && !self.feed_started {
            self.table_prefix = None;
        }
        match self.feed_selecting_table(buf) {
            Ok(()) => Ok(buf.len()),
            Err(error) => {
                let io = std::io::Error::other(error.to_string());
                self.failure = Failure::Pending(error);
                Err(io)
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Delivery {
    Done,
    Aborted,
}

// The caller retains the original input until planning accepts all windows.
fn stream_table_windows<S: PageSink>(
    settings: &Settings<'_, '_>,
    windows: &mut crate::sink::row_store::TableWindows,
    window_size: std::num::NonZeroUsize,
    sink: &mut S,
) -> Result<StreamStatus<Option<u32>>, RenderError> {
    use crate::sink::row_store::WindowColumns;

    let Some(columns) = windows.window_columns(
        settings.consumer_properties,
        &settings.resources.parse_limits(),
        sink.accepts_fixed_table_pages(),
    )?
    else {
        return Ok(StreamStatus::Completed(None));
    };
    let template_styles = matches!(columns, WindowColumns::Measure { templates: true });
    #[cfg(feature = "streaming-diagnostics")]
    settings.diagnostics.update(|mut stats| {
        stats.table_styles += 1;
        stats
    });
    let needs_replay = std::cell::Cell::new(false);
    let render = |shell| {
        #[cfg(feature = "streaming-diagnostics")]
        let started = std::time::Instant::now();
        let (document, status, has_events) = settings.layout_table_window(shell)?;
        #[cfg(feature = "streaming-diagnostics")]
        settings.diagnostics.update(|mut stats| {
            stats.table_window_layout_time += started.elapsed();
            stats
        });
        match status {
            LayoutStatus::Completed(layout) => {
                needs_replay.set(
                    needs_replay.get()
                        || has_events
                        || !layout.warnings().is_empty()
                        || !document.uncascaded.warnings.is_empty(),
                );
                Ok((document, layout))
            }
            LayoutStatus::Aborted => Err(RenderError::Layout(raikiri_traits::LayoutError::Aborted)),
        }
    };
    #[cfg(feature = "streaming-diagnostics")]
    let started = std::time::Instant::now();
    let table = windows.table();
    let defaults = &settings.defaults;
    let config = &settings.config;
    let resources = &settings.resources;
    let shared_fetches = &settings.shared_fetches;
    let registrations = settings.consumer_properties;
    let extra = resources.extra_stylesheets();
    let network = settings
        .network
        .as_ref()
        .map(|net| net as &dyn NetworkProvider);
    let options = resources.parse_options(&extra, network);
    let limits = resources.parse_limits();
    let large_table = windows.len() > window_size.get();
    let glyph_budget = if template_styles && large_table {
        sink.table_glyph_record_budget()
    } else {
        0
    };
    let fonts = resources.inline_engine_fonts();
    let plan_fonts = fonts.generations();
    let fonts_changed = || plan_fonts != fonts.generations();
    let replay = || {
        if config.signal.as_ref().is_some_and(|s| s.is_aborted()) {
            StreamStatus::Aborted
        } else {
            StreamStatus::Completed(None)
        }
    };
    // Measurement windows differ only in body rows. Their stylesheet sources,
    // origins and insertion order all come from the same document shell.
    let measured = (|| {
        if columns == WindowColumns::Fixed {
            #[cfg(feature = "streaming-diagnostics")]
            settings.diagnostics.update(|mut stats| {
                stats.fixed_table_rows_without_column_measurement += windows.len();
                stats
            });
            return Ok(());
        }
        let rules = windows.measurement_rules(&[], &limits)?;
        let separate_layout_rules = if registrations.is_empty()
            && limits.rule_tree_limits() == config.limits.rule_tree_limits()
        {
            None
        } else {
            Some(windows.measurement_rules(registrations, &config.limits)?)
        };
        let layout_rules = separate_layout_rules.as_ref().unwrap_or(&rules);
        windows.measure_columns(window_size, glyph_budget, |shell| {
            let document = assemble_resolved(
                resources,
                &config.media_context,
                shell,
                &options,
                &limits,
                Some(&rules),
            )?;
            crate::render::measure_table_columns(
                &document,
                defaults.clone(),
                config,
                resources,
                Some(shared_fetches),
                layout_rules,
                table,
            )
        })
    })();
    #[cfg(feature = "streaming-diagnostics")]
    settings.diagnostics.update(|mut stats| {
        stats.table_measure_time += started.elapsed();
        stats
    });
    #[cfg(feature = "streaming-diagnostics")]
    let started = std::time::Instant::now();
    let mut staging = true;
    let mut staged = 0u32;
    let page_limit = settings
        .config
        .limits
        .max_document_pages
        .unwrap_or(u32::MAX);
    let mut initial = None;
    let fixed_ranges =
        columns == WindowColumns::Fixed && sink.validates_fixed_table_sample_ranges();
    let sample_requested =
        (template_styles && measured.is_ok() && sink.wants_table_sample()) || fixed_ranges;
    if sample_requested && large_table {
        if fonts_changed() {
            return Ok(replay());
        }
        // Start with enough rows for several common page sizes. A denser page
        // can need a full window to establish its repeated-header geometry.
        let mut sample_rows = if fixed_ranges {
            window_size.get().min(144)
        } else {
            window_size.get()
        };
        let shell = windows.document(0..sample_rows).map_err(ParseError::Io)?;
        let (mut document, mut sample) = render(shell)?;
        if sample_rows < window_size.get() && sample.pages().len() < 3 && !needs_replay.get() {
            drop(document);
            drop(sample);
            sample_rows = window_size.get();
            (document, sample) = render(windows.document(0..sample_rows).map_err(ParseError::Io)?)?;
        }
        let row_nodes = windows.body_row_nodes(&document);
        drop(document);
        // An auto-layout table narrower than its measured preferred width
        // may wrap even when its first and last pages have uniform rows.
        let table_width = sample.page(0).and_then(|page| {
            let dom = page.dom();
            page.fragments()
                .find(|fragment| dom.local_name(fragment.node()) == Some("table"))
                .map(|fragment| fragment.rect().width)
        });
        let measured_ranges = glyph_budget > 0
            && sink.wants_table_sample_ranges()
            && windows
                .preferred_width()
                .zip(table_width)
                .is_some_and(|(a, b)| a > b);
        let variable_sample = || {
            let middle = body_rows(sample.page_at(1));
            (2..sample.pages().len() - 1).any(|p| body_rows(sample.page_at(p)) != middle)
        };
        // A sink may register fonts while asking for a sample, accepting
        // staged pages or discarding them. Never use a stale sample to
        // lay out another window or to commit a completed table.
        let invalid = || needs_replay.get() || fonts_changed();
        let mut whole_sample = false;
        if (fixed_ranges || measured_ranges)
            && !invalid()
            && sample.pages().len() >= 3
            && sample.pages().all(|p| p.margin_boxes().is_empty())
        {
            // Keep the two whole-table attempts disjoint even after a late decline.
            if fixed_ranges
                && sink.wants_direct_table()
                && sink.validates_wrapped_cells()
                && !variable_sample()
                && !invalid()
                && sample.pages().map(body_rows).sum::<usize>() == sample_rows
                && let Some(status) = stage_whole_table(
                    windows,
                    sink,
                    &sample,
                    page_limit,
                    config.signal.as_ref(),
                    invalid,
                    S::stage_direct_table,
                )?
            {
                return Ok(status);
            }
            if invalid() {
                return Ok(replay());
            }
            let options = mixed_table::MixedTableOptions {
                fixed_ranges,
                window_size: window_size.get(),
                page_limit,
                signal: config.signal.as_ref(),
                needs_replay: &invalid,
            };
            let result = mixed_table::stage(windows, sink, &sample, options, render);
            if config.signal.as_ref().is_some_and(|s| s.is_aborted()) {
                if matches!(result, Ok(mixed_table::RangeResult::Completed(_))) {
                    sink.discard_staged_table_pages();
                }
                return Ok(StreamStatus::Aborted);
            }
            match result? {
                mixed_table::RangeResult::Completed(count) => {
                    return Ok(StreamStatus::Completed(Some(count)));
                }
                mixed_table::RangeResult::WholeSample => whole_sample = true,
                mixed_table::RangeResult::Declined => {}
            }
        }
        if whole_sample
            && fixed_ranges
            && !needs_replay.get()
            && sink.validates_wrapped_cells()
            && !invalid()
            && variable_sample()
            && sample.pages().map(body_rows).sum::<usize>() == sample_rows
            && let Some(status) = stage_whole_table(
                windows,
                sink,
                &sample,
                page_limit,
                config.signal.as_ref(),
                invalid,
                S::stage_variable_table,
            )?
        {
            return Ok(status);
        }
        if !invalid()
            && (whole_sample
                || (windows
                    .preferred_width()
                    .zip(table_width)
                    .is_some_and(|(preferred, available)| preferred <= available)
                    && sample.pages().map(body_rows).sum::<usize>() == window_size.get()))
            && sample.pages().all(|page| page.margin_boxes().is_empty())
            && let Some((start, first, last, expected_pages)) =
                ending_sample(&sample, windows.len())
            && expected_pages <= page_limit
        {
            let ending_shell = windows
                .document(start..windows.len())
                .map_err(ParseError::Io)?;
            let (_, ending) = render(ending_shell)?;
            if !invalid()
                && ending.pages().len() == 2
                && ending.pages().all(|page| page.margin_boxes().is_empty())
                && body_rows(ending.page_at(0)) == first
                && body_rows(ending.page_at(1)) == last
            {
                let mut rows = TableTextRows {
                    start: 0,
                    end: windows.len(),
                    windows,
                    signal: config.signal.as_ref(),
                    next: 0,
                    next_cell: 0,
                };
                let result = sink.stage_table_sample(&sample, &ending, &mut rows);
                let aborted = config
                    .signal
                    .as_ref()
                    .is_some_and(|signal| signal.is_aborted());
                if !aborted
                    && let Ok(Some(count)) = result
                    && count == expected_pages
                    && rows.next == rows.row_count()
                    && !invalid()
                {
                    return Ok(StreamStatus::Completed(Some(count)));
                }
                sink.discard_staged_table_pages();
                if aborted {
                    return Ok(StreamStatus::Aborted);
                }
                result.map_err(RenderError::Io)?;
            }
        }
        // The planner assumes its first layout contains the full lookahead.
        if sample_rows == window_size.get() {
            initial = Some((row_nodes, sample));
        }
    }
    // A declined sample may have changed the fonts used for both the
    // measured columns and the first window. No pages have been delivered.
    if fonts_changed() {
        return Ok(replay());
    }
    windows.discard_glyph_records();
    let mut stage_failed = false;
    let plan = measured.and_then(|()| {
        windows.plan_pages_with(window_size, initial, render, |layout, pages| {
            for local in pages {
                if !staging || needs_replay.get() {
                    break;
                }
                if settings
                    .config
                    .signal
                    .as_ref()
                    .is_some_and(|signal| signal.is_aborted())
                {
                    return Err(RenderError::Layout(raikiri_traits::LayoutError::Aborted));
                }
                if staged >= page_limit {
                    staging = false;
                    break;
                }
                let next = staged + 1;
                let page = StreamPage::from_window(layout, local, staged, next);
                if !page.page().margin_boxes().is_empty() {
                    staging = false;
                    break;
                }
                #[cfg(feature = "streaming-diagnostics")]
                let started = std::time::Instant::now();
                let result = sink.stage_table_page(page);
                #[cfg(feature = "streaming-diagnostics")]
                settings.diagnostics.update(|mut stats| {
                    stats.table_stage_time += started.elapsed();
                    stats
                });
                match result {
                    Ok(true) => {
                        staged = next;
                        if fonts_changed() {
                            return Ok(std::ops::ControlFlow::Break(()));
                        }
                    }
                    Ok(false) => {
                        staging = false;
                        break;
                    }
                    Err(error) => {
                        stage_failed = true;
                        return Err(RenderError::Io(error));
                    }
                }
            }
            // A stale column width can make the next window exceed the
            // page limit even when the table fits with the current fonts.
            Ok(if fonts_changed() {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            })
        })
    });
    if stage_failed
        || (staged != 0 && (!staging || needs_replay.get() || !matches!(plan, Ok(Some(_)))))
    {
        sink.discard_staged_table_pages();
    }
    #[cfg(feature = "streaming-diagnostics")]
    settings.diagnostics.update(|mut stats| {
        stats.table_plan_time += started.elapsed();
        stats
    });
    let plan = match plan {
        Ok(Some(plan)) => plan,
        Ok(None) => return Ok(replay()),
        Err(RenderError::Layout(raikiri_traits::LayoutError::Aborted)) => {
            return Ok(StreamStatus::Aborted);
        }
        Err(error) => return Err(error),
    };
    #[cfg(feature = "streaming-diagnostics")]
    settings.diagnostics.update(|mut stats| {
        stats.table_plans += 1;
        stats
    });
    // A sink may change shared fonts when declining or discarding staged
    // pages. Both column widths and page ranges may now be stale. All
    // staged pages have been discarded before restarting from the input.
    if needs_replay.get() || (!staging && fonts_changed()) {
        return Ok(replay());
    }
    #[cfg(feature = "streaming-diagnostics")]
    let started = std::time::Instant::now();
    let result = if staging {
        if settings
            .config
            .signal
            .as_ref()
            .is_some_and(|signal| signal.is_aborted())
        {
            sink.discard_staged_table_pages();
            StreamStatus::Aborted
        } else {
            StreamStatus::Completed(staged)
        }
    } else {
        deliver_table_windows(
            sink,
            windows,
            &plan,
            settings.config.limits.max_document_pages,
            settings.config.signal.as_ref(),
            |shell| {
                settings
                    .layout_table_window(shell)
                    .map(|(_, status, _)| status)
            },
        )?
    };
    #[cfg(feature = "streaming-diagnostics")]
    settings.diagnostics.update(|mut stats| {
        stats.table_delivery_time += started.elapsed();
        stats
    });
    Ok(match result {
        StreamStatus::Completed(count) => StreamStatus::Completed(Some(count)),
        StreamStatus::Aborted => StreamStatus::Aborted,
    })
}

fn stage_whole_table<S: PageSink>(
    windows: &mut crate::sink::row_store::TableWindows,
    sink: &mut S,
    sample: &DocumentLayout,
    page_limit: u32,
    signal: Option<&raikiri_traits::AbortSignal>,
    invalid: impl Fn() -> bool,
    stage: impl FnOnce(
        &mut S,
        &DocumentLayout,
        &mut TableTextRows<'_>,
        u32,
    ) -> std::io::Result<Option<u32>>,
) -> Result<Option<StreamStatus<Option<u32>>>, RenderError> {
    let mut rows = TableTextRows {
        start: 0,
        end: windows.len(),
        windows,
        signal,
        next: 0,
        next_cell: 0,
    };
    let result = stage(sink, sample, &mut rows, page_limit);
    let aborted = signal.is_some_and(|signal| signal.is_aborted());
    if !aborted
        && let Ok(Some(count)) = result
        && count as usize >= sample.pages().len()
        && count <= page_limit
        && count as usize <= rows.row_count()
        && rows.next == rows.row_count()
        && !invalid()
    {
        return Ok(Some(StreamStatus::Completed(Some(count))));
    }
    sink.discard_staged_table_pages();
    if aborted {
        return Ok(Some(StreamStatus::Aborted));
    }
    result.map_err(RenderError::Io)?;
    Ok(None)
}

fn body_rows(page: Page<'_>) -> usize {
    let dom = page.dom();
    page.fragments()
        .filter(|fragment| {
            let node = fragment.node();
            dom.local_name(node) == Some("tr")
                && dom.parent(node).and_then(|parent| dom.local_name(parent)) == Some("tbody")
        })
        .count()
}

// A full first page establishes the repeated header on the final page.
// This predicts a template only; the sink must still check every actual row.
fn ending_sample(sample: &DocumentLayout, total: usize) -> Option<(usize, usize, usize, u32)> {
    let pages = sample.pages().len();
    if pages < 3 {
        return None;
    }
    let first = body_rows(sample.page_at(0));
    let middle = body_rows(sample.page_at(1));
    if first == 0 || middle == 0 || (2..pages - 1).any(|p| body_rows(sample.page_at(p)) != middle) {
        return None;
    }
    let remaining = total.checked_sub(first)?.checked_sub(1)?;
    let last = remaining % middle + 1;
    let expected_pages = u32::try_from(remaining / middle).ok()?.checked_add(2)?;
    Some((
        total.checked_sub(first + last)?,
        first,
        last,
        expected_pages,
    ))
}

// Only plain table windows without consumer events enter this path.
fn deliver_table_windows<S: PageSink>(
    sink: &mut S,
    windows: &mut crate::sink::row_store::TableWindows,
    plan: &[crate::sink::row_store::PlannedTableWindow],
    max_pages: Option<u32>,
    signal: Option<&raikiri_traits::AbortSignal>,
    mut layout: impl FnMut(UncascadedDocument) -> Result<LayoutStatus, RenderError>,
) -> Result<StreamStatus<u32>, RenderError> {
    let limit = u64::from(max_pages.unwrap_or(u32::MAX));
    let total = plan.iter().fold(0u64, |sum, window| {
        sum.saturating_add(window.pages.len() as u64)
    });
    if total > limit {
        return Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit,
            actual: total,
        });
    }
    let total = total as u32;
    let aborted = || signal.is_some_and(|s| s.is_aborted());
    let mut index = 0;
    for window in plan {
        if aborted() {
            return Ok(StreamStatus::Aborted);
        }
        let shell = windows
            .document(window.rows.clone())
            .map_err(RenderError::Io)?;
        let LayoutStatus::Completed(result) = layout(shell)? else {
            return Ok(StreamStatus::Aborted);
        };
        if window.pages.end > result.pages().len() {
            return Err(RenderError::Configuration(
                "table pagination changed during output".to_owned(),
            ));
        }
        for local in window.pages.clone() {
            if aborted() {
                return Ok(StreamStatus::Aborted);
            }
            let page = StreamPage::from_window(&result, local, index, total);
            sink.page(page, Vec::new()).map_err(RenderError::Io)?;
            index += 1;
        }
    }
    if aborted() {
        Ok(StreamStatus::Aborted)
    } else {
        Ok(StreamStatus::Completed(index))
    }
}

/// Hand pages `*delivered..until` of `laid_out` to `sink`, with the events
/// bucketed for them in `by_page`, advancing `*delivered` past each page.
fn deliver<S: PageSink>(
    sink: &mut S,
    laid_out: &DocumentLayout,
    by_page: &mut PageEvents,
    delivered: &mut u32,
    until: u32,
    page_count_placeholder: Option<u32>,
    signal: Option<&raikiri_traits::AbortSignal>,
) -> Result<Delivery, RenderError> {
    while *delivered < until {
        if signal.is_some_and(|signal| signal.is_aborted()) {
            return Ok(Delivery::Aborted);
        }
        let index = *delivered;
        let mut view = laid_out.page_at(index as usize);
        if let Some(placeholder) = page_count_placeholder {
            view = view.with_deferred_page_count(placeholder);
        }
        let page = StreamPage {
            layout: laid_out,
            page: view,
        };
        let events = if by_page.is_empty() {
            Vec::new()
        } else {
            by_page.remove(&(index as usize)).unwrap_or_default()
        };
        sink.page(page, events).map_err(RenderError::Io)?;
        *delivered += 1;
    }
    Ok(Delivery::Done)
}

/// The number standing for the page count on pages delivered before it is
/// known: all nines, with as many digits as the page limit has.
fn page_count_placeholder(config: &LayoutConfig) -> u32 {
    let digits = config
        .limits
        .max_document_pages
        .map_or(u32::MAX.ilog10() + 1, |limit| limit.max(1).ilog10() + 1)
        .min(9);
    10_u32.pow(digits) - 1
}

/// The margin boxes of the first `delivered` pages, with the real page count,
/// for the pages whose margin boxes showed a page count placeholder when
/// delivered. Returns `None` when the abort signal fires.
///
/// Each running element is laid out once for each width it is shown at.
fn page_count_margin_boxes(
    laid_out: &DocumentLayout,
    delivered: u32,
    signal: Option<&raikiri_traits::AbortSignal>,
    mut consume: impl FnMut(&Page<'_>, &[MarginBox]) -> std::io::Result<bool>,
) -> Result<Option<RebuiltMarginBoxes>, RenderError> {
    let mut boxes = Vec::new();
    let mut running = Vec::new();
    let mut layouts = super::page::OwnedRunningLayouts::default();
    for index in 0..delivered.min(laid_out.page_count()) {
        if signal.is_some_and(|signal| signal.is_aborted()) {
            return Ok(None);
        }
        let page = laid_out.page_at(index as usize);
        // A slot is deferred whatever the placeholder's value, so the
        // smallest one finds the slots without formatting a large number in
        // the content's counter style.
        let deferred = page
            .with_deferred_page_count(1)
            .margin_boxes()
            .iter()
            .any(|margin_box| !margin_box.deferred.is_empty());
        if deferred {
            let margin_boxes = page.margin_boxes();
            let consumed = consume(&page, &margin_boxes).map_err(RenderError::Io)?;
            if signal.is_some_and(|signal| signal.is_aborted()) {
                return Ok(None);
            }
            if consumed {
                continue;
            }
            for (position, margin_box) in margin_boxes.iter().enumerate() {
                if let Some(element) =
                    page.owned_margin_box_running_element(margin_box, &mut layouts)?
                {
                    running.push(PageCountRunningElement {
                        page: index,
                        margin_box: position,
                        layout: element.layout,
                        origin: element.origin,
                    });
                }
            }
            boxes.push((index, margin_boxes));
        }
    }
    Ok(Some((boxes, running, layouts.layouts)))
}

/// Rebuilt margin boxes per page, the running elements they show, and the
/// layouts those elements place.
type RebuiltMarginBoxes = (
    Vec<(u32, Vec<MarginBox>)>,
    Vec<PageCountRunningElement>,
    Vec<RunningElementLayout>,
);

/// The elements a layout left out, laid out as `display: none` because
/// they lie wholly on delivered pages.
struct LeftOut(Vec<bool>);

impl LeftOut {
    /// Whether the layout left out `node`, or the element generating it.
    fn holds(&self, node: NodeId) -> bool {
        let id = node.0 as usize;
        let owner = if id < self.0.len() {
            Some(id)
        } else {
            generated_origin(id).map(|(element, _)| element)
        };
        owner.is_some_and(|owner| self.0.get(owner).copied().unwrap_or(false))
    }
}

/// What a warning of an earlier layout is about.
#[derive(Debug, PartialEq, Eq)]
enum WarningSource {
    /// An element, which later layouts report again unless they leave it
    /// out.
    Node(NodeId),
    /// A replaced resource, which later layouts report again, or find
    /// loaded, unless they leave out every element showing it.
    Resource(url::Url),
}

/// The layout-time warnings of the content that a resumed layout leaves
/// out, as the last layout to lay that content out reported them.
///
/// The cascade and the preloads of every layout cover the whole document,
/// so their warnings are not kept: a layout reports them again. A preload
/// that failed is not requested again; the layout reports the warnings of the
/// earlier request (see `ImageRequests`). What a resumed layout does not
/// repeat is what laying out the content of delivered pages reports: the
/// warnings about its elements, and those of resolving the replaced
/// resources it shows.
#[derive(Default)]
struct EarlierWarnings {
    /// Each element or resource with the warnings about it, in the order
    /// first reported.
    sources: Vec<(WarningSource, Vec<RenderWarning>)>,
}

impl EarlierWarnings {
    /// Take the warnings of `laid_out`, which left out the elements for
    /// which `left_out` holds, in place of those that earlier layouts
    /// reported about the content it laid out again.
    fn record(&mut self, laid_out: &DocumentLayout, left_out: &LeftOut) {
        self.record_warnings(
            &laid_out.out.replaced_resources,
            laid_out.warnings(),
            left_out,
        );
    }

    /// [`Self::record`] for the `warnings` of a layout and the outcomes of
    /// the replaced resources it `resolved`.
    fn record_warnings(
        &mut self,
        resolved: &[(url::Url, Vec<RenderWarning>)],
        warnings: &[RenderWarning],
        left_out: &LeftOut,
    ) {
        // A layout with many resources, or with warnings about many elements,
        // asks one question about each of them, so the answers come from
        // sets and indexes rather than from scans of these lists.
        let resolved_urls: FxHashSet<&url::Url> = resolved.iter().map(|(url, _)| url).collect();
        self.sources.retain(|(source, _)| match source {
            WarningSource::Node(node) => left_out.holds(*node),
            WarningSource::Resource(url) => !resolved_urls.contains(url),
        });
        let mut position: FxHashMap<NodeId, usize> = FxHashMap::default();
        for (index, (source, _)) in self.sources.iter().enumerate() {
            if let WarningSource::Node(node) = source {
                position.entry(*node).or_insert(index);
            }
        }
        for warning in warnings {
            let Some(node) = warning.node_id else {
                continue;
            };
            match position.entry(node) {
                Entry::Occupied(held) => {
                    self.sources[*held.get()].1.push(warning.clone());
                }
                Entry::Vacant(free) => {
                    free.insert(self.sources.len());
                    self.sources
                        .push((WarningSource::Node(node), vec![warning.clone()]));
                }
            }
        }
        self.sources.extend(
            resolved
                .iter()
                .filter(|(_, warnings)| !warnings.is_empty())
                .map(|(url, warnings)| (WarningSource::Resource(url.clone()), warnings.clone())),
        );
    }

    /// The warnings held that `warnings` does not hold, once each.
    fn missing_from(self, warnings: &[RenderWarning]) -> Vec<RenderWarning> {
        // `RenderWarning` has no `PartialEq`, and its debug form shows every
        // field.
        let mut present: HashSet<String> = warnings
            .iter()
            .map(|warning| format!("{warning:?}"))
            .collect();
        self.sources
            .into_iter()
            .flat_map(|(_, warnings)| warnings)
            .filter(|warning| present.insert(format!("{warning:?}")))
            .collect()
    }
}

fn failed_earlier() -> RenderError {
    RenderError::Configuration("streaming layout input already failed".to_owned())
}

/// Drop the events of the elements shown on delivered pages, `delivered`:
/// the page of their first fragment carried them. A resumed layout leaves
/// out their fragments on those pages, so its first fragment of an element
/// that continues past them is not the element's first.
fn drop_delivered_events(events: &mut Vec<ConsumerPropertyEvent>, delivered: &DeliveredNodes) {
    events.retain(|event| !delivered.contains(event.node_id));
}

// A checkpoint can cover thousands of pages without a single event.
type PageEvents = FxHashMap<usize, Vec<ConsumerPropertyEvent>>;

/// Bucket `events` by the page of each element's first fragment. Events of
/// elements without fragments come back separately. Document order is kept
/// within each bucket.
fn events_by_first_page(
    laid_out: &DocumentLayout,
    events: Vec<ConsumerPropertyEvent>,
) -> (PageEvents, Vec<ConsumerPropertyEvent>) {
    let mut by_page = PageEvents::default();
    let mut unplaced = Vec::new();
    if events.is_empty() {
        return (by_page, unplaced);
    }

    // Index only nodes requested by consumers. A node can have several
    // properties and fragments; all its events belong to its first page.
    let mut first_page = FxHashMap::default();
    for event in &events {
        first_page.insert(event.node_id, None);
    }
    let mut remaining = first_page.len();
    'pages: for (index, page) in laid_out.pages().enumerate() {
        for fragment in page.fragments() {
            if let Some(slot @ None) = first_page.get_mut(&fragment.node()) {
                *slot = Some(index);
                remaining -= 1;
                if remaining == 0 {
                    break 'pages;
                }
            }
        }
    }
    for event in events {
        match first_page[&event.node_id] {
            Some(index) => by_page.entry(index).or_default().push(event),
            None => unplaced.push(event),
        }
    }
    (by_page, unplaced)
}

mod frontier;

#[cfg(test)]
mod tests;
