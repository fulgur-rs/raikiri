//! Owned layout results and borrowed per-page views for drawing consumers.

mod dom_view;
mod inline_svg;
mod navigation;
mod page;
mod running;
mod streaming;
mod targets;

pub use dom_view::DomView;
pub use navigation::{Anchor, AnchorIndex, Link};
pub use page::PlacedRunningElement;
pub use page::{ImageContent, InlineSvg, Page, PageGeometry, PageMode, PlacedImage, RasterImage};
pub use running::RunningElementLayout;
#[cfg(feature = "streaming-diagnostics")]
pub use streaming::StreamingDiagnostics;
pub use streaming::{
    PageCountRunningElement, PageSink, StreamPage, StreamStatus, StreamSummary, StreamingLayout,
    TableTextCell, TableTextRows,
};
// cov:ignore: public type re-exports have no executable mapping; API integration tests verify them.
pub use raikiri_dom::{
    ClipKind, ColumnRule, DecorationKind, DecorationLine, DecorationStyle, DeferredGlyph,
    DeferredSlot, DeferredValue, FontBlob, FontId, FontRef, FontVariation, Fragment, FragmentKind,
    GeneratedBox, GeneratedImageId, GeneratedKind, Glyph, LineBox, MarginBox,
    MarginBoxBackgroundImage, MarginBoxBorder, MarginBoxRunning, MarginBoxText, OverflowClip,
    PaintEvent, PositionedGlyphRun, RepeatKind, RootBox, RunSource, Synthesis, Tag, TextLineId,
    TextShadow,
};

use crate::render::{PipelineInputs, PipelineOutput, PipelineRun, run_pipeline_with_targets};
use crate::svg_rendering::SvgSettings;
use crate::{ConsumerPropertyRegistration, HtmlDocument, RenderResources, SvgRendering};
use raikiri_traits::{
    ConsumerPropertyObserver, LayoutConfig, NodeId, PageDefaults, RenderError, RenderWarning,
    WarningKind,
};
use rustc_hash::FxHashSet;

/// Result of [`layout`].
#[non_exhaustive]
pub enum LayoutStatus {
    /// Layout finished.
    Completed(DocumentLayout),
    /// The abort signal fired. No partial result is returned.
    ///
    /// When the signal fires while consumer property events are being
    /// delivered, the driver still delivers the remaining events of the same
    /// batch before returning. The consumer discards the per-call collection
    /// in that case; one observer call is not a success confirmation.
    Aborted,
}

/// Resources and observers for one [`layout`] call.
pub struct LayoutOptions<'r, 'a> {
    resources: Option<&'r RenderResources<'a>>,
    consumer_properties: &'r [ConsumerPropertyRegistration],
    property_observer: Option<&'r mut dyn ConsumerPropertyObserver>,
    preload_background_images: bool,
    max_running_layout_entries: usize,
    svg: SvgSettings,
    shared_fetches: Option<&'r crate::resources::SharedFetches>,
    /// Whether `resources` already has a response byte budget of its own
    /// for this layout, as a stream's resources have for all its layouts.
    own_budget: bool,
}

impl Default for LayoutOptions<'_, '_> {
    fn default() -> Self {
        Self {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            max_running_layout_entries: 128,
            svg: SvgSettings::default(),
            shared_fetches: None,
            own_budget: false,
        }
    }
}

impl<'r, 'a> LayoutOptions<'r, 'a> {
    /// Options with default resources and no observers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the outcomes of `@font-face` fetches, and the count and failures
    /// of CSS image requests, in `sources`, which outlive this layout,
    /// instead of in the layout's own.
    pub(crate) fn shared_fetches(mut self, sources: &'r crate::resources::SharedFetches) -> Self {
        self.shared_fetches = Some(sources);
        self
    }

    /// Count the response bytes of this layout against the budget of
    /// `resources` instead of its document's, as the layouts of one stream do.
    pub(crate) fn stream_resources(mut self, resources: &'r RenderResources<'a>) -> Self {
        self.resources = Some(resources);
        self.own_budget = true;
        self
    }

    /// Share this resource configuration with the layout. The layout counts
    /// its response bytes against the
    /// [`max_aggregate_resource_bytes`](crate::ResourceLimits::max_aggregate_resource_bytes)
    /// budget of its document, which the document's parse started on, and not
    /// against what other documents on the same resources spent.
    pub fn resources(mut self, resources: &'r RenderResources<'a>) -> Self {
        self.resources = Some(resources);
        self.own_budget = false;
        self
    }

    /// Register consumer-owned properties and receive their resolved values
    /// before [`layout`] returns.
    ///
    /// Events arrive in deterministic document order after the page count is
    /// fixed. When the abort signal fires during delivery, the remaining events
    /// of the same batch are still delivered and [`layout`] then reports an
    /// aborted status with no partial result. Keep a per-call collection and
    /// discard it unless the status is completed; one observer call is not a
    /// success confirmation.
    pub fn consumer_properties(
        mut self,
        registrations: &'r [ConsumerPropertyRegistration],
        observer: &'r mut dyn ConsumerPropertyObserver,
    ) -> Self {
        self.consumer_properties = registrations;
        self.property_observer = Some(observer);
        self
    }

    /// Maximum cached running-element layouts across all nodes and widths in
    /// one document layout. Defaults to 128; zero refuses every new entry.
    /// A first width counts, so 129 different nodes can also exhaust the default.
    /// Existing hits remain usable. New entries beyond the limit return
    /// [`RenderError::LimitExceeded`]; in-progress constructions reserve entries.
    /// A layout copies the element's subtree and ancestors, and one that
    /// copies more than 4096 nodes counts as one entry for each started block
    /// of 4096 nodes, up to the whole limit, so the limit also bounds the
    /// copied nodes the cache keeps: about half a million at the default, or
    /// one copy of a larger element. Owned margin-box layouts are
    /// independent and do not consume this cache budget.
    pub fn max_running_layout_entries(mut self, limit: usize) -> Self {
        self.max_running_layout_entries = limit;
        self
    }

    /// Whether to fetch and decode CSS background images during layout.
    /// Defaults to `true`.
    pub fn preload_background_images(mut self, enabled: bool) -> Self {
        self.preload_background_images = enabled;
        self
    }

    /// The rendering of an SVG picture whose element declares none with
    /// `--raikiri-svg-rendering`. Defaults to [`SvgRendering::Vector`].
    ///
    /// Layout does not draw SVG, so this changes no fragment; a consumer
    /// reads the choice for each picture from [`Page::svg_rendering`].
    pub fn svg_rendering(mut self, rendering: SvgRendering) -> Self {
        self.svg.rendering = rendering;
        self
    }

    /// Device pixels per CSS pixel for an SVG drawn as pixels, which a
    /// consumer reads from [`Page::svg_raster_scale`]. Defaults to `1`, so a
    /// raster is as large as the picture is on the page. A scale that is not
    /// finite and greater than zero is ignored.
    ///
    /// A vector rendering has no resolution, so this applies only to the
    /// pictures whose rendering is [`SvgRendering::Raster`], and to those
    /// that a vector scene cannot represent.
    pub fn svg_raster_scale(mut self, scale: f32) -> Self {
        self.svg = self.svg.with_raster_scale(scale);
        self
    }
}

/// Lay out `doc` into pages and keep the result for drawing.
///
/// The input document is borrowed and cloned internally, so it stays usable
/// after an error or abort. Only print media is supported; a screen media
/// context returns [`RenderError::Configuration`] before layout begins.
///
/// Consumer property events, when registered, are delivered after the page
/// count is fixed and before this function returns, in deterministic document
/// order. An abort that fires during delivery does not stop the current batch:
/// remaining events are still delivered, then an aborted status is returned
/// with no partial result. Discard the per-call collection unless the status
/// is completed.
///
/// ```
/// use raikiri_html::{
///     LayoutOptions, LayoutStatus, PageDefaults, RenderResources, LayoutConfig,
///     layout, parse_html_with_resources,
/// };
/// let document = parse_html_with_resources(
///     "<p>Hello</p>".as_bytes(), &RenderResources::new(),
/// )?;
/// if let LayoutStatus::Completed(result) = layout(
///     &document, PageDefaults::default(), LayoutConfig::default(), LayoutOptions::new(),
/// )? {
///     for page in result.pages() {
///         for fragment in page.fragments() {
///             let _border_box = fragment.rect();
///         }
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn layout(
    doc: &HtmlDocument,
    defaults: PageDefaults,
    config: LayoutConfig,
    options: LayoutOptions<'_, '_>,
) -> Result<LayoutStatus, RenderError> {
    let status = layout_resumed(doc, defaults, config, options, None)?;
    // Only a layout given a resume point can fail to resume.
    Ok(status.expect("a layout without a resume point always runs"))
}

/// [`layout`], resuming at `resume` when given. Returns `None` when the
/// layout cannot resume there.
pub(crate) fn layout_resumed<'r>(
    doc: &HtmlDocument,
    defaults: PageDefaults,
    config: LayoutConfig,
    options: LayoutOptions<'r, '_>,
    resume: Option<&'r crate::render::ResumePoint>,
) -> Result<Option<LayoutStatus>, RenderError> {
    if config.media_context.media_type() != crate::MediaType::Print {
        return Err(RenderError::Configuration(
            "Document layout requires print media".to_owned(),
        ));
    }
    let LayoutOptions {
        resources,
        consumer_properties,
        property_observer,
        preload_background_images,
        max_running_layout_entries,
        svg,
        shared_fetches,
        own_budget,
    } = options;
    // A layout spends what is left of its document's response byte budget,
    // whatever other documents on the same resources spent.
    let operation;
    let resources = match resources {
        Some(resources) if !own_budget => {
            operation = resources.sharing_budget(std::sync::Arc::clone(&doc.response_budget));
            Some(&operation)
        }
        resources => resources,
    };
    let signal = config.signal.clone();
    // A document can be laid out more than once below; its fonts are
    // fetched, and spend the response budget, once.
    let own_fetches;
    let shared_fetches = match shared_fetches {
        Some(fetches) => Some(fetches),
        None => {
            own_fetches = crate::resources::SharedFetches::default();
            Some(&own_fetches)
        }
    };
    let lay_out = |targets| {
        run_pipeline_with_targets(
            doc,
            defaults.clone(),
            &config,
            PipelineInputs {
                resources,
                consumer_properties,
                // The events are delivered once the layout is final, below.
                property_observer: None,
                preload_background_images,
                resume,
                shared_fetches,
            },
            targets,
        )
    };
    let finish = |run| match run {
        PipelineRun::Completed(out) => complete_layout(
            out,
            svg,
            max_running_layout_entries,
            resume,
            signal.as_ref(),
        ),
        PipelineRun::Aborted => Ok(Some(LayoutStatus::Aborted)),
        PipelineRun::NotResumed => Ok(None),
    };
    let mut status = finish(lay_out(None)?)?;
    // `target-counter()` and `target-counters()` read the counters of the
    // elements they name, the page among them, which only a layout finds.
    // A layout that resumes on later pages leaves the earlier targets out,
    // so it keeps what its first layout shows.
    let relayouts = if resume.is_none() {
        MAX_TARGET_RELAYOUTS
    } else {
        0
    };
    let mut targets = None;
    for _ in 0..relayouts {
        let Some(LayoutStatus::Completed(laid_out)) = &status else {
            break;
        };
        let references = targets::references(&laid_out.out.document, &laid_out.out.cascade);
        if references.is_empty() {
            break;
        }
        let found = std::sync::Arc::new(targets::values(laid_out, &references));
        if targets.as_ref() == Some(&found) {
            break;
        }
        targets = Some(std::sync::Arc::clone(&found));
        // Only the counter values are needed by the next pass. Assignment
        // alone would keep every old continuation alive until it finishes.
        drop((status, references));
        status = finish(lay_out(Some(found))?)?;
    }
    let aborted = || signal.as_ref().is_some_and(|signal| signal.is_aborted());
    if let (Some(LayoutStatus::Completed(laid_out)), Some(observer)) = (&status, property_observer)
        && !aborted()
    {
        for event in crate::render::resolved_consumer_property_events(
            &laid_out.out.document,
            &laid_out.out.cascade,
            consumer_properties,
        ) {
            observer
                .observe_event(event)
                .map_err(RenderError::Observer)?;
        }
    }
    // An abort that fires during delivery lets the batch finish, but the
    // layout is not handed out; one that fired before stops delivery.
    if aborted() {
        return Ok(Some(LayoutStatus::Aborted));
    }
    Ok(status)
}

/// The most times a document is laid out again with the values that
/// `target-counter()` found in its previous layout. A document whose values
/// move its targets to other pages keeps the values of its last layout,
/// even though they may still change.
const MAX_TARGET_RELAYOUTS: usize = 3;

/// The [`DocumentLayout`] of `out`, the result of a pipeline run. `None`
/// when the run cannot resume at `resume`.
fn complete_layout(
    mut out: Box<PipelineOutput>,
    svg: SvgSettings,
    max_running_layout_entries: usize,
    resume: Option<&crate::render::ResumePoint>,
    signal: Option<&raikiri_traits::AbortSignal>,
) -> Result<Option<LayoutStatus>, RenderError> {
    out.svg = svg;
    // A paragraph or subtree is reported once, however many of the page
    // layouts it appears in.
    let layouts = std::iter::once((&out.document, &out.cascade)).chain(
        out.continuations
            .iter()
            .map(|continuation| (&continuation.document, &continuation.cascade)),
    );
    let mut omitted = OncePerNode::default();
    let mut approximated = OncePerNode::default();
    for (document, cascade) in layouts {
        let project = |(node, reason)| (navigation::source_node(document, node), reason);
        omitted.extend(
            document
                .omitted_text_run_roots(cascade)
                .into_iter()
                .map(project),
        );
        approximated.extend(
            document
                .paint_order_approximations(cascade)
                .into_iter()
                .map(project),
        );
    }
    out.warnings
        .extend(omitted.entries.into_iter().map(|(node, reason)| {
            RenderWarning::new(
                WarningKind::TextRunsOmitted,
                format!("text runs are not reported for this paragraph: {reason}"),
            )
            .node_id(Some(node))
        }));
    out.warnings
        .extend(approximated.entries.into_iter().map(|(node, reason)| {
            RenderWarning::new(
                WarningKind::PaintOrderApproximated,
                format!("paint order is approximated for this subtree: {reason}"),
            )
            .node_id(Some(node))
        }));
    if signal.is_some_and(|signal| signal.is_aborted()) {
        return Ok(Some(LayoutStatus::Aborted));
    }
    let rendered = navigation::build_rendered(&out);
    let anchors = navigation::build_anchors(DomView::new(&out.document), &out);
    let running = build_running_index(&out);
    let running = if let Some(point) = resume {
        let Some(restored) = running.with_confirmed_prefix(&point.running, point.first_page) else {
            return Ok(None);
        };
        restored
    } else {
        running
    };
    let running = std::sync::Arc::new(running);
    // One set of SVG text faces and one raster work budget for the whole
    // layout: its continuations and running elements share those of the
    // pages around them.
    let svg_shared = inline_svg::SharedSvg::default();
    let running_layouts =
        running::LayoutCache::new(&running, svg_shared.clone(), max_running_layout_entries);
    let caches = (0..=out.continuations.len())
        .map(|_| DocumentCaches::new(svg_shared.clone(), running.clone()))
        .collect();
    if signal.is_some_and(|signal| signal.is_aborted()) {
        return Ok(Some(LayoutStatus::Aborted)); // cov:ignore: needs the abort signal to fire while the running elements are indexed
    }
    Ok(Some(LayoutStatus::Completed(DocumentLayout {
        out,
        anchors,
        rendered,
        running,
        running_layouts,
        resumed: resume.is_some(),
        caches,
    })))
}

/// Reports about nodes, in the order first reported, with one report per
/// node: the first one wins.
#[derive(Default)]
struct OncePerNode {
    entries: Vec<(NodeId, &'static str)>,
    /// The nodes of `entries`, for the question asked of every new entry.
    /// Only [`Self::extend`] adds to either, so they stay the same set.
    seen: FxHashSet<NodeId>,
}

impl OncePerNode {
    /// Report the `entries` of a node that has no report yet.
    fn extend(&mut self, entries: impl IntoIterator<Item = (NodeId, &'static str)>) {
        for entry in entries {
            if self.seen.insert(entry.0) {
                self.entries.push(entry);
            }
        }
    }
}

/// An owned, laid-out document.
pub struct DocumentLayout {
    out: Box<PipelineOutput>,
    anchors: AnchorIndex,
    rendered: std::collections::HashSet<raikiri_traits::NodeId>,
    running: std::sync::Arc<raikiri_dom::RunningIndex>,
    running_layouts: running::LayoutCache,
    resumed: bool,
    /// Caches shared by the pages of each laid-out document, in
    /// [`crate::render::PipelineOutput::layout_slot_for_page`] order.
    caches: Vec<DocumentCaches>,
}

/// What the pages of one laid-out document share.
#[derive(Debug)]
struct DocumentCaches {
    // Each layout slot has an immutable document and cascade. Text runs
    // separate first-line groups, so their paint walk has a distinct index.
    negative_levels: std::cell::OnceCell<raikiri_dom::paint_rules::NegativeLevels>,
    run_negative_levels: std::cell::OnceCell<raikiri_dom::paint_rules::NegativeLevels>,
    /// Prepared inline SVG sources.
    svg_sources: inline_svg::InlineSvgCache,
    /// The values of page-margin `element()` and `string()` references.
    margin_values: raikiri_dom::MarginBoxNamedValues,
}

impl DocumentCaches {
    /// Empty caches whose SVG pictures take their faces and raster work from
    /// `svg_shared` and whose named strings follow the pages of `running`.
    fn new(
        svg_shared: inline_svg::SharedSvg,
        running: std::sync::Arc<raikiri_dom::RunningIndex>,
    ) -> Self {
        Self {
            negative_levels: Default::default(),
            run_negative_levels: Default::default(),
            svg_sources: inline_svg::InlineSvgCache::new(svg_shared),
            margin_values: raikiri_dom::MarginBoxNamedValues::with_page_index(running),
        }
    }
}

/// Index the running elements and named string assignments by the pages the
/// rendered content around them is on.
fn build_running_index(out: &PipelineOutput) -> raikiri_dom::RunningIndex {
    raikiri_dom::RunningIndex::build_with_layouts(
        &out.document,
        &out.cascade,
        out.slices.iter().map(|slice| {
            let (document, cascade) = out.layout_for_page(slice.page_index);
            (document, cascade, slice.page_index)
        }),
    )
}

impl DocumentLayout {
    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        u32::try_from(self.out.slices.len()).unwrap_or(u32::MAX)
    }

    /// Pages in order.
    pub fn pages(&self) -> impl ExactSizeIterator<Item = Page<'_>> + '_ {
        (0..self.out.slices.len()).map(move |i| self.page_at(i))
    }

    /// One page, or `None` when out of range.
    pub fn page(&self, index: u32) -> Option<Page<'_>> {
        let i = index as usize;
        (i < self.out.slices.len()).then(|| self.page_at(i))
    }

    fn page_at(&self, i: usize) -> Page<'_> {
        let page_index = self.out.slices[i].page_index;
        let (document, cascade) = self.out.layout_for_page(page_index);
        let caches = &self.caches[self.out.layout_slot_for_page(page_index)];
        // A right page pairs with the left page before it; the first page,
        // which has none, pairs with the one after it.
        let paired_style = if self.out.slices[i].page_index % 2 == 1 {
            None
        } else if i > 0 {
            self.out.page_styles.get(i - 1).map(|style| &**style)
        } else {
            self.out.page_styles.get(i + 1).map(|style| &**style)
        };
        Page {
            caches: Some(caches),
            window_node_ids: document.is_continuation_window(),
            document_index: page_index,
            slice: &self.out.slices[i],
            geometry: &self.out.geometries[i],
            style: &self.out.page_styles[i],
            document,
            cascade,
            page_count: self.page_count(),
            page_count_deferred: false,
            paired_style,
            running: Some(self.running_source()),
            svg_sources: &caches.svg_sources,
            svg: self.out.svg,
            // Compact pages resolve margin content on the source document.
            // Share its lazy traversal and string assignments across windows.
            margin_values: if document.is_continuation_window() {
                &self.caches[0].margin_values
            } else {
                &caches.margin_values
            },
        }
    }

    /// Lay running element `node` (`position: running(<name>)`) out at
    /// `width` CSS px, the content width of the page margin box that shows
    /// it (CSS GCPM 3 §1.2).
    ///
    /// Use [`Page::running_element`] to find the element a margin box shows
    /// on a page. Returns `None` when `node` is not a running element.
    ///
    /// The layout of an element depends only on the element and the width,
    /// so it is made once and kept: a margin box that shows the same element
    /// on many pages gets the same layout back for each page.
    ///
    /// New entries may return [`RenderError::LimitExceeded`] according to
    /// [`LayoutOptions::max_running_layout_entries`]. Existing references and
    /// exact-width hits remain valid after the budget is exhausted.
    pub fn layout_running_element(
        &self,
        node: raikiri_traits::NodeId,
        width: f32,
    ) -> Result<Option<&RunningElementLayout>, RenderError> {
        self.running_source().layout(node, width)
    }

    fn running_source(&self) -> running::RunningSource<'_> {
        running::RunningSource {
            index: &self.running,
            layouts: &self.running_layouts,
            // Resume lays out the first source-ID continuation, leaving
            // the original document without resolved image sizes and URLs.
            // Use that copy with the original, unskipped element styles.
            document: if self.resumed {
                &self.out.continuations[0].document
            } else {
                &self.out.document
            },
            cascade: &self.out.cascade,
            svg: self.out.svg,
        }
    }

    /// In-document link destinations, at the positions where the built-in
    /// painter draws them.
    pub fn anchors(&self) -> &AnchorIndex {
        &self.anchors
    }

    /// Whether `node` has at least one fragment on some page. `false` for an
    /// out-of-range node.
    pub fn is_rendered(&self, node: raikiri_traits::NodeId) -> bool {
        self.rendered.contains(&node)
    }

    /// Parse-time and layout-time warnings.
    pub fn warnings(&self) -> &[RenderWarning] {
        &self.out.warnings
    }

    /// The effective document base URL.
    pub fn base_url(&self) -> Option<&url::Url> {
        self.out.base_url.as_ref()
    }
}

#[cfg(test)]
mod tests;
