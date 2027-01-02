//! Later pages whose content width differs from the pages before them.
//!
//! The paginator lays the document out once, at the content width of its
//! first page, and slices that flow into pages. When `@page` rules give a
//! later page another content width (for example `@page :first` with wider
//! margins), the pages from that one on are taken from a copy of the
//! document laid out at their own width. The copy resumes at the source
//! position where the page began in the earlier layout: a block box, or a
//! paragraph line that a forced break in the copy also starts.
//!
//! In a document whose root lays its blocks out on vertical axes the pages
//! follow the x axis and lines run down the page, so the page area's height
//! takes the place of its width throughout.

use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use raikiri_dom::{
    CrossingBox, Document, PageLayoutControl, PageSlice, PageStart, PageStartToken,
    layout_pages_with_options,
};
use raikiri_style::CascadeResult;
use raikiri_style::property::{FloatValue, PageValue};
use raikiri_traits::{
    ImagePixelSource, LayoutError, NodeId, RenderWarning, ReplacedResolver, WarningKind,
};

use raikiri_dom::ResolvedPageGeometry;
use raikiri_dom::generated_content::generated_origin;

use super::left_out;
pub(super) mod compact;

/// Pages laid out again at their own content width.
#[doc(hidden)]
pub struct Continuation {
    /// Index of the first page taken from this layout.
    pub first_page: u32,
    /// The copy of the document these pages are laid out in.
    pub document: Document,
    /// The element cascade of `document`, with the page context of
    /// `first_page`.
    pub cascade: CascadeResult,
    /// Whether the pages were laid out again because their content was
    /// placed beside a float that ended on an earlier page.
    pub beside_floats: bool,
}

/// Record in the copies of the document the sizes of the images that the
/// margin boxes show with `content`. The copies were made before the images
/// were fetched, and the pages laid out in them are drawn from them.
pub(super) fn prepare_margin_box_images(
    continuations: &mut [Continuation],
    urls: &[String],
    source: &dyn ImagePixelSource,
    base_url: Option<&url::Url>,
) {
    for continuation in continuations {
        continuation
            .document
            .prepare_margin_box_image_urls(urls, source, base_url);
    }
}

/// Inputs shared by every relayout of one layout run.
#[doc(hidden)]
pub struct ContinuationInputs<'a> {
    /// The document as it was before its first layout.
    pub pristine: &'a Document,
    /// The element cascade of the document with the page context of a page.
    pub cascade_for_page: &'a dyn Fn(&PageSlice) -> CascadeResult,
    /// The geometry of each page of a page list. A page's geometry follows
    /// from that page alone, so a relayout resolves only the pages it lays
    /// out and keeps the geometries of the pages before them.
    pub page_geometries: &'a dyn Fn(&[PageSlice]) -> Vec<ResolvedPageGeometry>,
    pub resolver: &'a dyn ReplacedResolver,
    pub base_url: Option<&'a url::Url>,
    /// The environment images choose their sources in (see
    /// [`raikiri_dom::PageImageOptions::media_context`]).
    pub media_context: Option<&'a raikiri_style::MediaContext>,
    pub max_pages: Option<u32>,
    pub abort_check: &'a dyn Fn() -> bool,
    /// Elements that every relayout lays out as `display: none`: content
    /// wholly before the pages being laid out (see
    /// [`raikiri_dom::Document::skip_layout`]).
    pub skipped: &'a [usize],
    /// Where the run's warnings go, if anywhere: once the run laid out
    /// [`MAX_FLOAT_RELAYOUTS`] copies for pages beside floats that ended on
    /// an earlier page, it warns that later such pages are left as the
    /// earlier layout placed them.
    pub warnings: Option<&'a Mutex<Vec<RenderWarning>>>,
}

#[cfg(test)]
thread_local! {
    /// Whether relayouts on this thread leave content out of their copies.
    pub(crate) static LEAVE_CONTENT_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Disable only extraction, keeping the existing float and sibling handling.
    pub(crate) static EXTRACT_WINDOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// How many windowed copies relayouts on this thread kept.
    pub(crate) static WINDOWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many copies that leave the content before their start out
    /// relayouts on this thread kept.
    pub(crate) static LEFT_OUT_BEFORE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// How many copies of the document relayouts on this thread made.
    pub(super) static RELAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static MEASURE_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static SCHEDULE_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The axis the pages of a layout follow. The paginator lays lines out at
/// the page area's extent across it and slices the flow along it.
#[derive(Clone, Copy)]
enum PageAxis {
    /// The flow runs down the page: lines are as long as the page area is
    /// wide.
    Y,
    /// The flow of a root whose blocks stack on vertical axes runs across
    /// the page: lines are as long as the page area is tall.
    X,
}

impl PageAxis {
    fn of(document: &Document, cascade: &CascadeResult) -> Self {
        match raikiri_dom::pages_follow_x_axis(document, cascade) {
            Some(_) => Self::X,
            None => Self::Y,
        }
    }

    /// The extent of the page area that lines are laid out across.
    fn inline_size(self, geometry: ResolvedPageGeometry) -> f32 {
        match self {
            Self::Y => geometry.content_box.width,
            Self::X => geometry.content_box.height,
        }
    }

    /// The extent of the page area along the flow.
    fn block_size(self, geometry: ResolvedPageGeometry) -> f32 {
        match self {
            Self::Y => geometry.content_box.height,
            Self::X => geometry.content_box.width,
        }
    }

    /// The page steps and widths arguments of the paginator for pages whose
    /// extents along the flow are `steps` and across it `inline_sizes`. On
    /// x the paginator takes the extents along the flow as page widths and
    /// lays every page out at the inline size of the page box it is given.
    fn layout_schedule<'a>(
        self,
        steps: &'a [f32],
        inline_sizes: &'a [f32],
    ) -> (&'a [f32], &'a [f32]) {
        match self {
            Self::Y => (steps, inline_sizes),
            Self::X => (&[], steps),
        }
    }

    /// The page box that measuring pages `extent` long along the flow are
    /// projected onto, and the pages they are projected as.
    ///
    /// On y the measuring page box is grown by `extent`. On x the page area's
    /// width is the containing block of the root and the edge that flow
    /// positions count from, so it stays as laid out; a page ending `extent`
    /// after the last measuring page gives that page its extent instead.
    fn measuring_pages(
        self,
        page_box: raikiri_traits::PageBox,
        measured: &[PageSlice],
        extent: f32,
    ) -> (raikiri_traits::PageBox, Vec<PageSlice>) {
        let mut pages = measured.to_vec();
        match self {
            Self::Y => {
                let mut page_box = page_box;
                page_box.height += extent;
                (page_box, pages)
            }
            Self::X => {
                if let Some(last) = measured.last() {
                    pages.push(PageSlice {
                        page_index: last.page_index + 1,
                        content_origin_y: last.content_origin_y + extent,
                        page_name: None,
                    });
                }
                (page_box, pages)
            }
        }
    }
}

/// Content widths closer than this are the same width.
const WIDTH_TOLERANCE: f32 = 0.01;
/// Where a relayout's page start may land from where the earlier layout had it.
const POSITION_TOLERANCE: f32 = 0.5;
/// A page start this close to the top of its page, in px, is at the top.
const OFFSET_EPSILON: f32 = 0.01;
/// How far, in px, the lead page of a relayout reaches below where the page
/// start's offset puts its end, when the page start is below the top of its
/// page. The earlier layout's offset and the copy's differ by rounding, and a
/// lead page that ended above the bottom of its last box would cut a sliver
/// off that box onto the resumed page. Rounding beyond this still does.
const LEAD_SLACK: f32 = 2.0e-3;
/// The room the page the relayout is first measured on leaves beyond where
/// the earlier layout placed the page start.
const MEASURE_HEIGHT: f32 = 1.0e6;
/// Relayouts of one continuation before its page schedule must be stable.
const MAX_SCHEDULE_PASSES: usize = 3;
/// Measurements of one continuation before it gives up finding its page
/// start within the document's page limit.
const MAX_MEASURE_PASSES: usize = 8;
/// The pages of the first layout that a windowed relayout lays out beyond
/// the next page of another width, for the pages that leaving the content
/// after the window out changes.
const WINDOW_SLACK: u32 = 2;
/// The pages of the first layout that a windowed relayout first lays out
/// when no page of another width after it is known yet.
const WINDOW_PAGES: u32 = 8;
/// The pages of the first layout tried, from the end of a window on, for
/// one whose start can be named.
const WINDOW_END_CANDIDATES: usize = 4;
/// Copies one layout run lays out for pages whose content was placed beside
/// a float that ended on an earlier page. Each lays out the rest of the
/// document again.
const MAX_FLOAT_RELAYOUTS: usize = 8;

/// The pages of one layout, with its document and cascade.
struct Segment<'d> {
    document: &'d Document,
    cascade: &'d CascadeResult,
}

/// Relay out every page run whose content width differs from the run before it.
///
/// `slices` and `geometries` describe the pages of `document`, which must
/// already be projected onto them. On return they describe the final pages;
/// pages from each continuation's `first_page` on come from that
/// continuation. A page whose start cannot be named, such as one that only
/// continues a tall box or starts inside columns, keeps the width of the
/// layout before it, and the next page of another width whose start can be
/// named is resumed instead. A start that cannot be resumed ends the search,
/// and the remaining pages keep the width of the layout before them.
#[doc(hidden)]
pub fn continue_at_page_widths(
    inputs: &ContinuationInputs<'_>,
    document: &Document,
    cascade: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
) -> Result<Vec<Continuation>, LayoutError> {
    let left_out = LeftOut::new(inputs, document, cascade, slices.len());
    continue_from(
        inputs,
        &left_out,
        document,
        cascade,
        slices,
        geometries,
        Vec::new(),
        0,
    )
}

/// Lay the document out from the page and start in `resume`, and
/// relay out every later page run of another content width, as
/// [`continue_at_page_widths`] does.
///
/// `slices` and `geometries` describe pages `0..=page`; the pages before
/// `page` are left as they are, without content. On success they describe
/// every page and the continuations hold the content of the pages from
/// `page` on. Extra geometries after the resumed page seed the first
/// schedule only and are replaced by the actual pages. `resume` holds the
/// boxes crossing `start` in the earlier layout, which the relayout continues.
/// Returns `None` when the relayout does not reproduce the page start.
pub(super) fn resume_at(
    inputs: &ContinuationInputs<'_>,
    document: &Document,
    cascade: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    resume: &super::ResumePoint,
    cascade_for: &compact::WindowCascade<'_>,
) -> Result<Option<Vec<Continuation>>, LayoutError> {
    let page = resume.first_page as usize;
    let axis = PageAxis::of(document, cascade);
    let prepare = || {
        Relayout::new(
            inputs,
            axis,
            slices,
            geometries,
            RelayoutStart {
                page,
                start: resume.start,
                earlier: Some(&resume.earlier_fragments),
                content_before: None,
                left_out: &[],
            },
        )
    };
    let layout = prepare();
    // Equal page widths do not guarantee identical line breaks. The scheduled
    // pass verifies the token and its offset. On a miss, measure a fresh copy
    // so the speculative pass cannot affect the retry.
    let copy = if let Some(y) = resume.line.and_then(|line| layout.resume_line_y(line)) {
        // A stale position can spill content onto an extra page before
        // token validation. Only the measured layout can confirm that limit.
        match layout.resume_at_token(y) {
            Ok(None) | Err(LayoutError::PageLimitExceeded { .. }) => prepare().run()?,
            result => result?,
        }
    } else {
        layout.run()?
    };
    let Some(copy) = copy else {
        return Ok(None);
    };
    slices.truncate(page);
    slices.extend(copy.pages);
    geometries.truncate(page);
    geometries.extend(copy.geometries);
    // The first resumed run still has source IDs. Use its visible suffix
    // to size later windows, leaving already delivered groups out.
    match compact::attempt(
        inputs,
        &copy.continuation.document,
        page,
        &copy.continuation.cascade,
        slices,
        geometries,
        cascade_for,
    ) {
        Ok(mut windows) => {
            windows.insert(0, copy.continuation);
            Ok(windows)
        }
        Err(error) => error.recover(|| {
            // The original document has no projection for choosing a window end.
            let left_out = LeftOut::new(inputs, document, cascade, 0);
            continue_from(
                inputs,
                &left_out,
                document,
                cascade,
                slices,
                geometries,
                vec![copy.continuation],
                page,
            )
        }),
    }
    .map(Some)
}

/// [`continue_at_page_widths`] from the page run starting at `run_start`,
/// whose pages come from the last of `continuations`, or from `document`
/// when there is none.
#[allow(clippy::too_many_arguments)]
fn continue_from(
    inputs: &ContinuationInputs<'_>,
    left_out: &LeftOut<'_>,
    document: &Document,
    cascade: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    mut continuations: Vec<Continuation>,
    mut run_start: usize,
) -> Result<Vec<Continuation>, LayoutError> {
    // For each continuation whose pages end at a window, how to lay it out
    // again to the end of the document.
    let mut redos: Vec<Option<Redo>> = continuations.iter().map(|_| None).collect();
    let mut beside_floats = BesideFloats::default();
    loop {
        let segment = match continuations.last() {
            Some(continuation) => Segment {
                document: &continuation.document,
                cascade: &continuation.cascade,
            },
            None => Segment { document, cascade },
        };
        let axis = PageAxis::of(segment.document, segment.cascade);
        let run_width = axis.inline_size(geometries[run_start]);
        let other_widths: Vec<u32> = (run_start + 1..slices.len())
            .filter(|&page| {
                (axis.inline_size(geometries[page]) - run_width).abs() > WIDTH_TOLERANCE
            })
            .map(|page| page as u32)
            .collect();
        let float_pages = beside_floats.pages(axis, &segment, run_start);
        let mut candidates: Vec<u32> = other_widths.iter().chain(&float_pages).copied().collect();
        candidates.sort_unstable();
        candidates.dedup();
        // A float page that is not also a page of another width may start
        // inside a float going on from an earlier page: a copy that leaves
        // out the floats before it keeps that float whole.
        let in_floats: Vec<u32> = float_pages
            .iter()
            .copied()
            .filter(|page| !other_widths.contains(page))
            .collect();
        let next =
            segment
                .document
                .first_page_start_in_floats(segment.cascade, candidates, &in_floats);
        if let Some((float_page, start)) = next
            && float_pages.contains(&float_page)
        {
            // A float that ended before the page moved its content aside. A
            // page of another width is laid out without the float too, when
            // the float can be left out.
            let page = float_page as usize;
            let before =
                segment
                    .document
                    .page_content_before(segment.cascade, float_page, start.token);
            let resume = Resume {
                page,
                start,
                content_before: &before,
                segment: &segment,
            };
            match beside_floats.relayout(inputs, left_out, slices, geometries, &resume)? {
                Some(relaid_out) => {
                    slices.truncate(page);
                    slices.extend(relaid_out.pages);
                    geometries.truncate(page);
                    geometries.extend(relaid_out.geometries);
                    continuations.push(relaid_out.continuation);
                    redos.push(None);
                    beside_floats.relaid_out_from(page);
                    run_start = page;
                    continue;
                }
                None => {
                    beside_floats.refused.insert(page);
                }
            }
            if !other_widths.contains(&float_page) {
                continue;
            }
        }
        let relaid_out = match next {
            Some((page, start)) => {
                let page = page as usize;
                let before =
                    segment
                        .document
                        .page_content_before(segment.cascade, page as u32, start.token);
                let resume = Resume {
                    page,
                    start,
                    content_before: &before,
                    segment: &segment,
                };
                let windows = windows_for(
                    axis,
                    geometries,
                    page,
                    redos.last().is_some_and(Option::is_some),
                    left_out.first_pages,
                );
                relayout_with_windows(
                    inputs, left_out, axis, slices, geometries, &resume, &windows,
                )?
                .map(|relaid_out| {
                    let redo = relaid_out.windowed.then(|| Redo {
                        page,
                        start,
                        content_before: before,
                        slices: slices[page..].to_vec(),
                        geometries: geometries[page..].to_vec(),
                    });
                    (page, relaid_out, redo)
                })
            }
            None => None,
        };
        let Some((page, relaid_out, redo)) = relaid_out else {
            // The pages of a window end before the document does: lay the
            // window out to the end, and look for the next run there.
            let redone = redo_window(
                inputs,
                left_out,
                document,
                cascade,
                slices,
                geometries,
                &mut continuations,
                &mut redos,
            );
            match redone? {
                Some(page) => {
                    run_start = page;
                    continue;
                }
                None => break,
            }
        };
        slices.truncate(page);
        slices.extend(relaid_out.pages);
        geometries.truncate(page);
        geometries.extend(relaid_out.geometries);
        continuations.push(relaid_out.continuation);
        redos.push(redo);
        beside_floats.relaid_out_from(page);
        run_start = page;
    }
    Ok(continuations)
}

/// The pages of one layout run laid out again because their content was
/// placed beside a float that ended on an earlier page.
#[derive(Default)]
struct BesideFloats {
    /// The copies laid out for such pages.
    laid_out: usize,
    /// Pages that no copy could be laid out for.
    refused: std::collections::HashSet<usize>,
    /// Whether the run was told that it reached [`MAX_FLOAT_RELAYOUTS`].
    limit_reported: bool,
}

impl BesideFloats {
    /// The pages after `run_start` of `segment` whose content was placed
    /// beside a float that ended on an earlier page, and that are still to
    /// be tried. A root whose blocks stack on vertical axes has none.
    fn pages(&self, axis: PageAxis, segment: &Segment<'_>, run_start: usize) -> Vec<u32> {
        if matches!(axis, PageAxis::X) || self.limit_reported {
            return Vec::new();
        }
        segment
            .document
            .pages_beside_ended_floats(segment.cascade)
            .into_iter()
            .filter(|&page| page as usize > run_start && !self.refused.contains(&(page as usize)))
            .collect()
    }

    /// Relay out the pages from `resume`, whose content the segment placed
    /// beside a float that ended on an earlier page, without that float.
    ///
    /// The copy leaves out the content wholly before the page start, which
    /// holds the float, and lays out the rest of the document. `None` when
    /// that content cannot be left out, when the run already laid out
    /// [`MAX_FLOAT_RELAYOUTS`] such copies, which it reports once, or when
    /// the copy does not reproduce the page start.
    fn relayout(
        &mut self,
        inputs: &ContinuationInputs<'_>,
        left_out: &LeftOut<'_>,
        slices: &[PageSlice],
        geometries: &[ResolvedPageGeometry],
        resume: &Resume<'_, '_>,
    ) -> Result<Option<RelaidOut>, LayoutError> {
        let document = resume.segment.document;
        let token = resume.start.token.node();
        let before = left_out.before_ended_floats(document, token, resume.page..slices.len());
        if before.is_empty() {
            return Ok(None);
        }
        if self.laid_out == MAX_FLOAT_RELAYOUTS {
            self.limit_reported = true;
            if let Some(warnings) = inputs.warnings {
                warnings
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(limit_warning());
            }
            return Ok(None);
        }
        let crossing = document.crossing_boxes(resume.page as u32);
        let start = RelayoutStart {
            page: resume.page,
            start: resume.start,
            earlier: Some(&crossing),
            content_before: Some(resume.content_before),
            left_out: &before,
        };
        let copy = relayout_from(inputs, PageAxis::Y, slices, geometries, start)?;
        Ok(copy.map(|mut copy| {
            self.laid_out += 1;
            copy.continuation.beside_floats = true;
            copy
        }))
    }

    /// Note that a copy now lays out the pages from `page` on, so the pages
    /// after it no copy could be laid out for may be tried again.
    fn relaid_out_from(&mut self, page: usize) {
        self.refused.retain(|&refused| refused <= page);
    }
}

/// The warning that the run laid out [`MAX_FLOAT_RELAYOUTS`] copies for
/// pages beside floats that ended on an earlier page.
fn limit_warning() -> RenderWarning {
    RenderWarning::new(
        WarningKind::FloatRelayoutLimitReached,
        format!(
            "content beside floats that ended on an earlier page was laid out again \
             on {MAX_FLOAT_RELAYOUTS} pages; later such pages keep the width beside the float"
        ),
    )
}

/// The windows, in pages of the first layout, that a relayout from page
/// `page` tries. A page of another width after it, among the pages
/// `geometries` describe, is the one the window must reach. When there is
/// none and `windowed`, the pages end at an earlier window, so a page of
/// another width can still follow them: windows of growing size look for
/// one, up to `first_pages`.
fn windows_for(
    axis: PageAxis,
    geometries: &[ResolvedPageGeometry],
    page: usize,
    windowed: bool,
    first_pages: u32,
) -> Vec<u32> {
    let width = axis.inline_size(geometries[page]);
    let next_run = (page + 1..geometries.len())
        .find(|&later| (axis.inline_size(geometries[later]) - width).abs() > WIDTH_TOLERANCE);
    match (axis, next_run) {
        (PageAxis::X, _) => Vec::new(),
        (PageAxis::Y, Some(next_run)) => vec![(next_run - page) as u32 + WINDOW_SLACK],
        (PageAxis::Y, None) if windowed => {
            std::iter::successors(Some(WINDOW_PAGES), |&pages| pages.checked_mul(2))
                .take_while(|&pages| pages < first_pages)
                .collect()
        }
        (PageAxis::Y, None) => Vec::new(),
    }
}

/// How to lay a windowed continuation out again without its window.
struct Redo {
    page: usize,
    start: PageStart,
    content_before: Vec<usize>,
    /// The pages, from `page` on, that the continuation replaced, and their
    /// geometries.
    slices: Vec<PageSlice>,
    geometries: Vec<ResolvedPageGeometry>,
}

/// Lay the last continuation out again to the end of the document when its
/// pages end at a window, and give back the page it begins at.
///
/// A windowed continuation is kept only when a later continuation resumes
/// within its window; when that one cannot be laid out after all, the pages
/// after the window would be missing. When the last continuation cannot be
/// laid out without its window either, it is dropped, its pages are those it
/// replaced again, and the continuation before it is looked at in turn.
/// `None` when no continuation ends at a window.
#[allow(clippy::too_many_arguments)]
fn redo_window(
    inputs: &ContinuationInputs<'_>,
    left_out: &LeftOut<'_>,
    document: &Document,
    cascade: &CascadeResult,
    slices: &mut Vec<PageSlice>,
    geometries: &mut Vec<ResolvedPageGeometry>,
    continuations: &mut Vec<Continuation>,
    redos: &mut Vec<Option<Redo>>,
) -> Result<Option<usize>, LayoutError> {
    let mut redone = None;
    while redone.is_none()
        && let Some(redo) = redos.last_mut().and_then(Option::take)
    {
        redos.pop();
        continuations.pop();
        slices.truncate(redo.page);
        slices.extend(redo.slices);
        geometries.truncate(redo.page);
        geometries.extend(redo.geometries);
        let segment = continuations
            .last()
            .map_or(Segment { document, cascade }, |continuation| Segment {
                document: &continuation.document,
                cascade: &continuation.cascade,
            });
        let axis = PageAxis::of(segment.document, segment.cascade);
        let resume = Resume {
            page: redo.page,
            start: redo.start,
            content_before: &redo.content_before,
            segment: &segment,
        };
        #[cfg(feature = "rendering-diagnostics")]
        crate::rendering_diagnostics::record(|work| work.retries.window_expansion += 1);
        let relaid_out =
            relayout_with_windows(inputs, left_out, axis, slices, geometries, &resume, &[])?;
        redone = relaid_out.map(|relaid_out| {
            slices.truncate(redo.page);
            slices.extend(relaid_out.pages);
            geometries.truncate(redo.page);
            geometries.extend(relaid_out.geometries);
            continuations.push(relaid_out.continuation);
            redos.push(None);
            redo.page
        });
    }
    Ok(redone)
}

/// Where the next continuation resumes the segment it continues.
struct Resume<'a, 'd> {
    page: usize,
    start: PageStart,
    /// The content the segment has before the token of `start` on its page.
    content_before: &'a [usize],
    segment: &'a Segment<'d>,
}

/// A continuation with its pages, numbered from its first page, and their
/// geometries.
struct RelaidOut {
    continuation: Continuation,
    pages: Vec<PageSlice>,
    geometries: Vec<ResolvedPageGeometry>,
    /// Whether the pages end before the document does, at the end of a
    /// window: they reach a page of another width, which a later
    /// continuation lays out, so the pages after it are dropped.
    windowed: bool,
}

/// Relay out the pages from `resume`, leaving out as much of the document
/// as is safe.
///
/// The copy first leaves out the content wholly before the page start and,
/// for each of `windows`, the content wholly after that many pages of the
/// first layout from the start. A windowed copy is kept only when the pages
/// before the window's end reach a page of another width that a later
/// continuation can resume at. When no window does, the copy lays out the
/// rest of the document; when leaving the content before the start out does
/// not reproduce the page start, the copy lays out the whole document.
fn relayout_with_windows(
    inputs: &ContinuationInputs<'_>,
    left_out: &LeftOut<'_>,
    axis: PageAxis,
    slices: &[PageSlice],
    geometries: &[ResolvedPageGeometry],
    resume: &Resume<'_, '_>,
    windows: &[u32],
) -> Result<Option<RelaidOut>, LayoutError> {
    let segment = resume.segment;
    let token = resume.start.token.node();
    // Content is left out only of copies whose pages run down the flow.
    let before = match axis {
        PageAxis::X => Vec::new(),
        PageAxis::Y => left_out.before(segment.document, token),
    };
    // Root and body retain their fragments across the resumed page. Other
    // boxes crossing the start begin anew in the copy, unless the content
    // before them is left out: they then continue their fragments, and
    // keep the top the segment gave them.
    let roots: Vec<_> = root_boxes(segment.document).collect();
    let all_crossing = segment.document.crossing_boxes(resume.page as u32);
    let root_crossing: Vec<CrossingBox> = all_crossing
        .iter()
        .copied()
        .filter(|crossing| roots.contains(&(crossing.node.0 as usize)))
        .collect();
    // Content before the start can still paint from the page of the start
    // on: the tail of a box overflowing its parent, a box offset down, or
    // generated text past where the page start names it.
    let before = if left_out.reaches(
        &before,
        segment.document,
        resume.page..slices.len(),
        &all_crossing,
    ) {
        Vec::new()
    } else {
        before
    };
    // `continues` tells whether the content before the start is left out.
    #[cfg(feature = "rendering-diagnostics")]
    let tried = std::cell::Cell::new(false);
    let relayout = |left: &[usize], continues: bool| {
        #[cfg(feature = "rendering-diagnostics")]
        if tried.replace(true) {
            crate::rendering_diagnostics::record(|work| work.retries.window_expansion += 1);
        }
        relayout_from(
            inputs,
            axis,
            slices,
            geometries,
            RelayoutStart {
                page: resume.page,
                start: resume.start,
                earlier: Some(if continues {
                    &all_crossing
                } else {
                    &root_crossing
                }),
                content_before: Some(resume.content_before),
                left_out: left,
            },
        )
    };
    for &pages_ahead in windows {
        let Some((cut, after)) = left_out.after(token, pages_ahead) else {
            break;
        };
        let left: Vec<usize> = before.iter().chain(&after).copied().collect();
        let Some(mut copy) = relayout(&left, !before.is_empty())? else {
            break;
        };
        if reaches_the_next_run(axis, &copy, cut) {
            copy.windowed = true;
            #[cfg(test)]
            count_left_out(!before.is_empty(), true);
            return Ok(Some(copy));
        }
    }
    if !before.is_empty()
        && let Some(copy) = relayout(&before, true)?
    {
        #[cfg(test)]
        count_left_out(!before.is_empty(), false);
        return Ok(Some(copy));
    }
    relayout(&[], false)
}

/// Count a kept copy that leaves `before` out, and a window when `windowed`.
#[cfg(test)]
fn count_left_out(before: bool, windowed: bool) {
    if before {
        LEFT_OUT_BEFORE.with(|count| count.set(count.get() + 1));
    }
    if windowed {
        WINDOWED.with(|count| count.set(count.get() + 1));
    }
}

/// Whether the pages of `copy` before the one its window ends on, where
/// `cut` begins, reach a page of another width whose start a later
/// continuation can resume at. Leaving out the content after `cut` changes
/// only the pages from that one on.
fn reaches_the_next_run(axis: PageAxis, copy: &RelaidOut, cut: usize) -> bool {
    let cut = raikiri_traits::NodeId::new(cut as u64);
    let document = &copy.continuation.document;
    // A copy that ends before `cut` holds only pages before it.
    let end = copy
        .pages
        .iter()
        .position(|slice| {
            document
                .page_fragments(slice.page_index)
                .any(|fragment| fragment.node() == cut)
        })
        .unwrap_or(copy.pages.len());
    let width = axis.inline_size(copy.geometries[0]);
    let other_widths = (1..end)
        .filter(|&index| (axis.inline_size(copy.geometries[index]) - width).abs() > WIDTH_TOLERANCE)
        .map(|index| copy.pages[index].page_index);
    document
        .first_page_start(&copy.continuation.cascade, other_widths)
        .is_some()
}

/// What the copies of one layout run may leave out of their layout.
struct LeftOut<'d> {
    pristine: &'d Document,
    /// The element cascade of the document.
    cascade: &'d CascadeResult,
    /// The first layout of the document, whose pages name where a window of
    /// pages ends.
    first: &'d Document,
    /// The number of pages of `first`; none when it was not laid out.
    first_pages: u32,
    /// Whether the document lets any content be left out.
    allowed: bool,
    /// Whether the content before a page start can be left out too.
    before_allowed: bool,
    /// The first page of `first` that each node has a fragment on.
    node_pages: std::cell::OnceCell<Vec<u32>>,
}

impl<'d> LeftOut<'d> {
    fn new(
        inputs: &ContinuationInputs<'d>,
        first: &'d Document,
        cascade: &'d CascadeResult,
        first_pages: usize,
    ) -> Self {
        #[cfg(test)]
        let enabled = LEAVE_CONTENT_OUT.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let enabled = true;
        let allowed = enabled && left_out::may_leave_content_out(inputs.pristine, cascade);
        Self {
            pristine: inputs.pristine,
            cascade,
            first,
            first_pages: u32::try_from(first_pages).unwrap_or(u32::MAX),
            allowed,
            before_allowed: allowed
                && !left_out::layout_roots_paint_their_box(inputs.pristine, cascade)
                && !left_out::has_absolute_boxes(inputs.pristine, cascade),
            node_pages: std::cell::OnceCell::new(),
        }
    }

    /// The elements wholly before `token` that a copy resuming at `token`
    /// can leave out, laid out in `layout`; none when it cannot leave any
    /// out. A float or a positioned box there could reach the pages from
    /// the start on, so none is left out then. Nor is any when a box
    /// crossing the start paints images over its box, which the copy begins
    /// lower.
    fn before(&self, layout: &Document, token: usize) -> Vec<usize> {
        self.skipped_before(layout, token)
            .filter(|skipped| {
                !left_out::holds_out_of_flow_boxes(self.pristine, self.cascade, skipped, true)
            })
            .unwrap_or_default()
    }

    /// The elements wholly before `token` that a copy resuming at `token`
    /// can leave out, as [`LeftOut::before`] finds them, but with the floats
    /// among them: none of their content may be on `pages` of `layout`,
    /// where the copy is laid out.
    fn before_ended_floats(
        &self,
        layout: &Document,
        token: usize,
        pages: Range<usize>,
    ) -> Vec<usize> {
        // A page that starts inside a float keeps the whole float, which
        // goes on from where the earlier pages left it.
        let floats = |id: &usize| {
            self.cascade.computed.get(*id).is_some_and(|computed| {
                matches!(computed.float, FloatValue::Left | FloatValue::Right)
            })
        };
        let outermost_float = std::iter::once(token)
            .chain(self.pristine.ancestors(token))
            .filter(floats)
            .last();
        self.skipped_before(layout, outermost_float.unwrap_or(token))
            .filter(|skipped| {
                !left_out::holds_out_of_flow_boxes(self.pristine, self.cascade, skipped, false)
                    && !self.reaches(skipped, layout, pages, &[])
            })
            .unwrap_or_default()
    }

    /// The elements wholly before `token`, laid out in `layout`, when the
    /// document lets a copy leave them out and no box crossing the start
    /// paints images over its box, which the copy begins lower.
    fn skipped_before(&self, layout: &Document, token: usize) -> Option<Vec<usize>> {
        let crossing_images = self.pristine.ancestors(token).any(|ancestor| {
            self.cascade
                .computed
                .get(ancestor)
                .is_some_and(left_out::paints_images_over_its_box)
        });
        if !self.before_allowed || crossing_images {
            return None;
        }
        left_out::skipped_before(self.pristine, layout, self.cascade, token)
    }

    /// Whether content of the subtrees of `roots`, or boxes generated for
    /// it, is on pages `pages` of `layout`. A box of `roots` crossing onto
    /// the first of them with none of its lines there continues its
    /// fragment instead.
    fn reaches(
        &self,
        roots: &[usize],
        layout: &Document,
        pages: Range<usize>,
        crossing: &[CrossingBox],
    ) -> bool {
        if roots.is_empty() {
            return false;
        }
        let inside = left_out::inside_subtrees(self.pristine, roots);
        let is_inside = |id: usize| {
            let owner = generated_origin(id).map_or(id, |(element, _)| element);
            inside.get(owner).copied().unwrap_or(false)
        };
        let first = pages.start;
        let continued = |page: usize, node: NodeId| {
            page == first
                && roots.contains(&(node.0 as usize))
                && crossing.iter().any(|crossing| crossing.node == node)
        };
        pages.into_iter().any(|page| {
            layout.page_fragments(page as u32).any(|fragment| {
                is_inside(fragment.node().0 as usize) && !continued(page, fragment.node())
            }) || layout.page_text_roots(page as u32).any(is_inside)
        })
    }

    /// Where a window of `pages_ahead` pages of the first layout from the
    /// page holding `token` ends, and the elements wholly after that point
    /// that a copy laying out the window can leave out; `None` when the
    /// first layout ends before it or nothing there can be left out.
    fn after(&self, token: usize, pages_ahead: u32) -> Option<(usize, Vec<usize>)> {
        if !self.allowed {
            return None;
        }
        let first_page = *self.node_pages().get(token)?;
        let end = first_page.checked_add(pages_ahead)?;
        let (cut_page, start) = self.first.first_page_start(
            self.cascade,
            (end..self.first_pages).take(WINDOW_END_CANDIDATES),
        )?;
        let cut = start.token.node();
        let after = left_out::skipped_after(self.pristine, self.first, self.cascade, cut)?;
        // Content after the cut that paints in the window, such as a box
        // offset up or pulled up by a negative margin, must stay.
        let window = first_page as usize..cut_page as usize;
        (!after.is_empty() && !self.reaches(&after, self.first, window, &[]))
            .then_some((cut, after))
    }

    /// The first page of the first layout that each node has a fragment on,
    /// or `u32::MAX`.
    fn node_pages(&self) -> &[u32] {
        self.node_pages.get_or_init(|| {
            let mut pages = vec![u32::MAX; self.pristine.node_count()];
            for page in (0..self.first_pages).rev() {
                for fragment in self.first.page_fragments(page) {
                    if let Some(first) = usize::try_from(fragment.node().0)
                        .ok()
                        .and_then(|node| pages.get_mut(node))
                    {
                        *first = page;
                    }
                }
            }
            pages
        })
    }
}

/// Source root boxes whose fragment sequences span continuation layouts.
fn root_boxes(document: &Document) -> impl Iterator<Item = usize> {
    let root = document.document_element_index();
    let body =
        raikiri_dom::paint_rules::find_paint_root(document).filter(|body| Some(*body) != root);
    [root, body].into_iter().flatten()
}

/// Root and body fragments on the pages that `continuations` lay out, out of
/// `page_count` pages, as [`Document::continue_fragments_after`] takes them
/// for the layout before the first continuation.
#[doc(hidden)]
pub fn root_fragments_after(
    document: &Document,
    continuations: &[Continuation],
    page_count: usize,
) -> Vec<(raikiri_traits::NodeId, u32)> {
    root_boxes(document)
        .map(|root| {
            let node = raikiri_traits::NodeId::new(root as u64);
            let count = continuations
                .iter()
                .enumerate()
                .flat_map(|(index, continuation)| {
                    let end = continuations
                        .get(index + 1)
                        .map_or(page_count, |next| next.first_page as usize);
                    (continuation.first_page as usize..end)
                        .map(move |page| (continuation, page as u32))
                })
                .filter(|(continuation, page)| {
                    continuation.document.page_fragments(*page).any(|fragment| {
                        if continuation.document.is_continuation_window() {
                            continuation
                                .document
                                .source_node_index(fragment.node().0 as usize)
                                == Some(root)
                        } else {
                            fragment.node() == node
                        }
                    })
                })
                .count();
            (node, count as u32)
        })
        .collect()
}

/// Where a relayout resumes the document, and what the earlier layout has
/// there.
struct RelayoutStart<'a> {
    /// The page the relayout begins at.
    page: usize,
    /// Where the earlier layout began that page.
    start: PageStart,
    /// The boxes crossing `start` in the earlier layout, which the relayout
    /// continues.
    earlier: Option<&'a [CrossingBox]>,
    /// The content the earlier layout has before the token of `start` on its
    /// page. The relayout does not reproduce the page start when it puts
    /// other content there.
    content_before: Option<&'a [usize]>,
    /// Elements the copy lays out as `display: none`, besides
    /// [`ContinuationInputs::skipped`]: content wholly before the page start
    /// or wholly after the pages the copy is laid out for.
    left_out: &'a [usize],
}

/// The heights of the pages that a relayout lays out: a lead page first when
/// content comes before the page start, then each page from the resumed one
/// on.
struct Schedule {
    /// The height of the page that ends where the resumed page begins.
    /// Without content before that point the copy needs no such page.
    lead: Option<f32>,
}

impl Schedule {
    /// The schedule for a copy whose page start lies `token_y` from its
    /// first measuring page, when the earlier layout had it `offset` down its
    /// page. A page start below its page's top edge leaves the lead page a
    /// little [`LEAD_SLACK`] taller.
    fn new(token_y: f32, offset: f32) -> Self {
        let lead = token_y - offset;
        let slack = if offset > OFFSET_EPSILON {
            LEAD_SLACK
        } else {
            0.0
        };
        Self {
            lead: (lead > POSITION_TOLERANCE).then_some(lead + slack),
        }
    }

    /// The number of pages before the resumed one.
    fn skipped(&self) -> usize {
        usize::from(self.lead.is_some())
    }

    /// The page steps for the lead page and then pages with `geometries`.
    fn steps(&self, axis: PageAxis, geometries: &[ResolvedPageGeometry]) -> Vec<f32> {
        self.lead
            .into_iter()
            .chain(geometries.iter().map(|&geometry| axis.block_size(geometry)))
            .collect()
    }

    /// Whether the resumed page of `laid_out` does not begin where the lead
    /// page ends.
    fn misses_the_lead(&self, laid_out: &[PageSlice]) -> bool {
        laid_out
            .get(self.skipped())
            .map(|slice| slice.content_origin_y)
            .is_none_or(|origin| (origin - self.lead.unwrap_or(0.0)).abs() > POSITION_TOLERANCE)
    }
}

/// Check that every resolved page height in `next` matches the schedule
/// `used` for this pass. The next continuation handles width changes.
///
/// Check implicit pages against the last step or the pair selected by
/// [`PageLayoutControl::with_page_sides`]. Each page consumes one cached
/// step, even when the pattern repeats in pairs. Beyond that range the
/// caller must retry with explicit heights to confirm the page origins.
fn schedule_is_stable(next: &[f32], used: &[f32], repeat_sides: bool) -> bool {
    let common = next.len().min(used.len());
    // Even a subpixel step difference can move a break across a boundary.
    if next[..common] != used[..common] {
        return false;
    }
    if next.len() <= used.len() {
        return true;
    }

    // The paginator accumulates repeated steps with the same rounding as
    // an explicit schedule. Beyond its cache we need an explicit retry.
    let Some(step) = used.last() else {
        return false;
    };
    let pattern = if repeat_sides && used.len() >= 3 {
        &used[used.len() - 2..]
    } else {
        std::slice::from_ref(step)
    };
    let tail = &next[common..];
    if tail.len() > PageLayoutControl::MAX_CUMULATIVE_STEPS
        || tail.iter().zip(pattern.iter().cycle()).any(|(a, b)| a != b)
    {
        return false;
    }
    // Require a finite, strictly increasing sequence before accepting an
    // implicit tail. At very large origins a positive step can round away.
    let mut origin = 0.0;
    next.iter().all(|&size| {
        let previous = origin;
        origin += size;
        origin.is_finite() && origin > previous
    })
}

/// A copy of the document that is laid out again at the content width of a
/// page.
struct Relayout<'a> {
    inputs: &'a ContinuationInputs<'a>,
    axis: PageAxis,
    /// The pages of the earlier layout.
    slices: &'a [PageSlice],
    /// The geometry of each of those pages.
    geometries: &'a [ResolvedPageGeometry],
    /// The geometry of the page the copy resumes at.
    geometry: ResolvedPageGeometry,
    /// Where the earlier layout placed that page in the document.
    origin_y: f32,
    resume: RelayoutStart<'a>,
    document: Document,
    cascade: CascadeResult,
}

/// Lay a copy of the document out at the width of the page that `resume`
/// names and resume it there. Returns the copy and its pages, numbered from
/// that page, or `None` when the copy does not reproduce the page start, or
/// puts content before the token on that page that `resume.content_before`,
/// the earlier layout's, does not have.
fn relayout_from<'a>(
    inputs: &'a ContinuationInputs<'a>,
    axis: PageAxis,
    slices: &'a [PageSlice],
    geometries: &'a [ResolvedPageGeometry],
    resume: RelayoutStart<'a>,
) -> Result<Option<RelaidOut>, LayoutError> {
    Relayout::new(inputs, axis, slices, geometries, resume).run()
}

pub(crate) fn is_text_or_simple_inline(dom: &Document, cascade: &CascadeResult, id: usize) -> bool {
    use raikiri_style::property::{DisplayValue, PositionValue, WritingMode};

    dom.get_node(id).is_some_and(|node| {
        if node.text_content().is_some() {
            return true;
        }
        let style = &cascade.computed[id];
        matches!(node.tag_name(), Some("span" | "em"))
            && style.display == DisplayValue::Inline
            && style.position == PositionValue::Static
            && style.float == FloatValue::None
            && style.writing_mode == WritingMode::HorizontalTb
            && !cascade.has_pseudo_style_on(raikiri_style::StyleNodeId::new(id as u64))
            && matches!(node.children.as_slice(), [text] if dom.get_node(*text).is_some_and(|n| n.text_content().is_some()))
    })
}

impl Relayout<'_> {
    fn run(mut self) -> Result<Option<RelaidOut>, LayoutError> {
        if let PageStartToken::Node(id) = self.resume.start.token
            && let Some(y) = self.plain_block_y(id)
        {
            return self.resume_at_token(y);
        }
        // The token was found on the earlier layout's page, and the copy lays out
        // the same source before it, so one of the measuring pages holds it.
        let Some(token_y) = self.measure_token_y()? else {
            return Ok(None); // cov:ignore: defensive; the copy lays out the same source before the token
        };
        self.resume_at_token(token_y)
    }
}

impl<'a> Relayout<'a> {
    /// The copy of the document for `resume`, with the element cascade of
    /// the page it resumes at.
    fn new(
        inputs: &'a ContinuationInputs<'a>,
        axis: PageAxis,
        slices: &'a [PageSlice],
        geometries: &'a [ResolvedPageGeometry],
        resume: RelayoutStart<'a>,
    ) -> Self {
        let mut cascade = (inputs.cascade_for_page)(&slices[resume.page]);
        let mut document = inputs.pristine.clone();
        document.skip_layout(&mut cascade, inputs.skipped);
        document.skip_layout(&mut cascade, resume.left_out);
        Self::prepared(inputs, axis, slices, geometries, resume, document, cascade)
    }

    fn prepared(
        inputs: &'a ContinuationInputs<'a>,
        axis: PageAxis,
        slices: &'a [PageSlice],
        geometries: &'a [ResolvedPageGeometry],
        resume: RelayoutStart<'a>,
        mut document: Document,
        mut cascade: CascadeResult,
    ) -> Self {
        #[cfg(test)]
        RELAYOUTS.with(|count| count.set(count.get() + 1));
        match resume.start.token {
            PageStartToken::Line { text, offset } => {
                document.set_continuation_break(Some((text, offset)));
            }
            // The copy breaks before the token without a forced break, which
            // would cut the margin above it that a forced break kept.
            token => document.set_continuation_margin(Some((token.node(), resume.start.offset))),
        }
        document.prepare_continuation_cascade(&mut cascade, resume.start.token);
        Self {
            inputs,
            axis,
            slices,
            geometries,
            geometry: geometries[resume.page],
            origin_y: slices[resume.page].content_origin_y,
            resume,
            document,
            cascade,
        }
    }

    fn automatic_page_names(&self) -> bool {
        self.cascade
            .page_values
            .iter()
            .all(|v| matches!(v, PageValue::Auto))
    }

    fn resume_line_y(&self, line: super::ResumeLine) -> Option<f32> {
        // A forced continuation break after a preserved newline can insert
        // an extra line. Measure such paragraphs directly.
        if self
            .cascade
            .computed
            .get(line.root)?
            .effective_white_space_collapse
            != raikiri_style::property::WhiteSpaceCollapse::Collapse
            || self.geometry.content_box.width != line.page_width
            || !line.top.is_finite()
            || line.top <= 0.0
        {
            return None;
        }
        Some(self.plain_block_y(line.root)? + line.top)
    }

    // A first text block can start at a known top margin. Streaming
    // keeps earlier siblings hidden. Compact windows remove them and
    // may also restore a chain of ancestors. In either case the scheduled
    // layout still verifies the token and its offset.
    fn plain_block_y(&self, id: usize) -> Option<f32> {
        use raikiri_style::property::{
            Contain, DisplayValue, OverflowValue, PositionValue, WhiteSpaceCollapse, WritingMode,
        };
        use raikiri_style::{
            ComputedLengthPercentageOrAuto::Px, ComputedLengthPercentageOrCalc, ComputedPadding,
        };

        let compact = self.document.is_continuation_window();
        if (!compact && self.inputs.skipped.is_empty())
            || self.resume.earlier.is_none()
            || self.resume.start.offset != 0.0
            // A compact window can omit the original owners.
            || (compact && !self.cascade.pseudo.is_empty())
            || !self.automatic_page_names()
        {
            return None;
        }
        let dom = &self.document;
        let root = dom.document_element_index()?;
        let styles = &self.cascade.computed;
        // Leading text establishes the first line. Later text and simple
        // inline elements can change wrapping without introducing a block
        // before it.
        let (&first, rest) = dom.get_node(id)?.children.split_first()?;
        if dom
            .get_node(first)?
            .text_content()
            .is_none_or(|s| s.trim().is_empty())
            || !rest
                .iter()
                .all(|&child| is_text_or_simple_inline(dom, &self.cascade, child))
        {
            return None;
        }
        // Earlier siblings are checked for omission below. Only the first
        // visible block and its ancestors can generate content before its text.
        let needs_measurement = |node: usize| {
            let style = &styles[node];
            self.cascade
                .has_pseudo_style_on(raikiri_style::StyleNodeId::new(node as u64))
                || style.display != DisplayValue::Block
                || style.position != PositionValue::Static
                || style.float != FloatValue::None
                || style.writing_mode != WritingMode::HorizontalTb
                || style.asks_for_columns()
                || style.effective_containment() != Contain::NONE
                || style.overflow.x != OverflowValue::Visible
                || style.overflow.y != OverflowValue::Visible
                || style.border.top.width().px() != 0.0
                || !matches!(
                    style.padding.top,
                    ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(0.0))
                )
        };
        if compact {
            // Only the first retained child of each zero-inset block
            // can start at the page origin. A retained predecessor can
            // still contribute a collapsed margin or a forced break.
            let mut node = id;
            loop {
                if needs_measurement(node) || !matches!(styles[node].margin.top, Px(0.0)) {
                    return None;
                }
                if node == root {
                    return Some(0.0);
                }
                let parent = dom.parent_of(node)?;
                if dom.get_node(parent)?.children.first() != Some(&node) {
                    return None;
                }
                node = parent;
            }
        }
        // A stream can keep zero-inset wrappers around the first visible
        // paragraph. Check each level, including preceding hidden siblings.
        let mut child = id;
        let body = loop {
            let parent = dom.parent_of(child)?;
            let node = dom.get_node(parent)?;
            let omitted = |&child: &usize| {
                dom.get_node(child).is_some_and(|node| {
                    if node.tag_name().is_some() {
                        return styles[child].display == DisplayValue::None;
                    }
                    styles[parent].effective_white_space_collapse == WhiteSpaceCollapse::Collapse
                        && node.text_content().is_some_and(|text| {
                            text.bytes()
                                .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                        })
                })
            };
            if needs_measurement(child)
                || !node
                    .children
                    .iter()
                    .take_while(|&&sibling| sibling != child)
                    .all(omitted)
            {
                return None;
            }
            if dom.parent_of(parent) == Some(root) && node.tag_name() == Some("body") {
                break parent;
            }
            if !matches!(styles[child].margin.top, Px(0.0))
                || !matches!(styles[parent].margin.top, Px(0.0))
            {
                return None;
            }
            child = parent;
        };
        if needs_measurement(root) || needs_measurement(body) {
            return None;
        }
        match (
            &styles[root].margin.top,
            &styles[body].margin.top,
            &styles[id].margin.top,
        ) {
            (Px(0.0), Px(parent), Px(top)) if *parent >= 0.0 && top >= parent => Some(*top),
            _ => None,
        }
    }

    /// Measure where the copy places the page start, on one page tall enough
    /// to hold everything before it. Page names would force a break before
    /// the token, such as the change to its own named page, and move it off
    /// the measuring page, so the measurement ignores them for breaking. The
    /// page the measurement ends then starts at that break, which the later
    /// layout, with the names, places there again.
    fn measure_token_y(&mut self) -> Result<Option<f32>, LayoutError> {
        #[cfg(test)]
        MEASURE_PASSES.with(|passes| passes.set(passes.get() + 1));
        // The changes of named page still give the boxes after them clearance,
        // as in the later layout: preparing the cascade had the document keep
        // them.
        // Reuse the measured paragraphs when streaming resumes with the
        // same cascade. Named pages require a temporary change in place,
        // which paragraph retention cannot detect.
        let page_values = if self.automatic_page_names() {
            if !self.inputs.skipped.is_empty() || self.document.is_continuation_window() {
                self.document.set_ifc_retain_paragraphs(true);
            }
            None
        } else {
            Some(std::mem::replace(
                &mut self.cascade.page_values,
                vec![PageValue::Auto; self.document.node_count()],
            ))
        };
        // The measuring page holds everything the earlier layout placed before
        // the token, with room to spare. Content that grows at this width can
        // still run past it, onto more measuring pages than the document's page
        // limit allows; the measurement then stops before the token and is
        // repeated on a page that holds everything it laid out, twice over.
        let mut measure_height = self.origin_y + self.resume.start.offset + MEASURE_HEIGHT;
        let control = PageLayoutControl::for_geometry_discovery(self.inputs.max_pages)
            .with_abort_check(self.inputs.abort_check);
        let mut token_y = None;
        for _pass in 0..MAX_MEASURE_PASSES {
            #[cfg(feature = "rendering-diagnostics")]
            if _pass > 0 {
                crate::rendering_diagnostics::record(|work| work.retries.measure_limit += 1);
            }
            let measured = self.lay_out_measuring_pages(measure_height, &control)?;
            // Content taller than one measuring page runs onto the next, so the
            // token's offset counts from the first measuring page.
            let first_origin = measured.first().map_or(0.0, |slice| slice.content_origin_y);
            token_y = measured.iter().find_map(|slice| {
                self.document
                    .page_token_offset(slice.page_index, self.resume.start.token)
                    .map(|offset| slice.content_origin_y - first_origin + offset)
            });
            if token_y.is_some() || !control.page_limit_reached() {
                break;
            }
            let last_origin = measured
                .last()
                .map_or(first_origin, |slice| slice.content_origin_y);
            measure_height = 2.0 * (last_origin - first_origin + measure_height);
        }
        if let Some(values) = page_values {
            self.cascade.page_values = values;
        }
        Ok(token_y)
    }

    /// Lay the copy out on one measuring page `height` tall and project it
    /// onto the measuring pages that results in.
    fn lay_out_measuring_pages(
        &mut self,
        height: f32,
        control: &PageLayoutControl,
    ) -> Result<Vec<PageSlice>, LayoutError> {
        let (steps, widths) = self
            .axis
            .layout_schedule(std::slice::from_ref(&height), &[]);
        // Only a cancellation landing in this pass fails it; the first
        // layout and projection already met the same work limits.
        let measured = layout_pages_with_options(
            &mut self.document,
            &self.cascade,
            self.geometry.page_box,
            raikiri_dom::PageLayoutOptions {
                page_steps: steps,
                page_widths: widths,
                images: Some(raikiri_dom::PageImageOptions {
                    resolver: self.inputs.resolver,
                    base_url: self.inputs.base_url,
                    media_context: self.inputs.media_context,
                }),
                control: Some(control),
            },
        )?;
        let (measure_box, projected) =
            self.axis
                .measuring_pages(self.geometry.page_box, &measured, height);
        let measure_geometries: Vec<_> = projected
            .iter()
            .map(|_| {
                (
                    measure_box,
                    self.geometry.margins,
                    self.geometry.content_insets,
                )
            })
            .collect();
        self.document
            .project_pages_with_control(
                &self.cascade,
                measure_box,
                &projected,
                &measure_geometries,
                control,
            )
            .map(|()| measured)
    }

    /// Lay the copy out from the page start, which lies `token_y` from its
    /// first measuring page, until the pages it lays out give the schedule
    /// that it was laid out with. `None` when the copy does not reproduce the
    /// page start.
    fn resume_at_token(mut self, token_y: f32) -> Result<Option<RelaidOut>, LayoutError> {
        let page = self.resume.page;
        let schedule = Schedule::new(token_y, self.resume.start.offset);
        let skipped = schedule.skipped();
        if let Some(earlier) = self.resume.earlier {
            self.document.continue_fragments(earlier.iter().copied());
        }
        let mut steps = schedule.steps(self.axis, &self.geometries[page..]);
        // Advancing a compact window usually reveals one more page.
        // Predict its height from the previous page on the same side,
        // including when only one page remains after the resume point.
        // The stability check still verifies every resolved step.
        if self.document.is_continuation_window()
            && let [.., same_side, _] = self.geometries
        {
            steps.push(self.axis.block_size(*same_side));
        }
        let max_pages = self.inputs.max_pages.map(|limit| {
            limit
                .saturating_sub(page as u32)
                .saturating_add(skipped as u32)
        });
        // Repeating a short last page can exhaust the budget before the
        // next side's actual height is known. Keep only the allowed prefix
        // until its steps agree, then confirm any overflow strictly.
        let mut confirm_limit = false;
        #[cfg(feature = "rendering-diagnostics")]
        let mut changed = false;
        let mut pass = 0;
        while pass < MAX_SCHEDULE_PASSES || confirm_limit {
            #[cfg(feature = "rendering-diagnostics")]
            if pass > 0 {
                crate::rendering_diagnostics::record(|work| {
                    if confirm_limit {
                        work.retries.strict_page_limit += 1;
                    } else if changed {
                        work.retries.height_changed += 1;
                    } else {
                        work.retries.schedule_short += 1;
                    }
                });
            }
            #[cfg(test)]
            SCHEDULE_PASSES.with(|passes| passes.set(passes.get() + 1));
            // A width relayout has an earlier projection to compare with.
            // Keep the full prefix, including any named pages, and try
            // its final pair for newly discovered pages. A streaming
            // checkpoint has no such projection. Changing its retries
            // can move a delivery boundary and change fragment extents.
            let repeat_sides = self.resume.content_before.is_some()
                && matches!(steps.as_slice(), [_, .., a, b] if a != b);
            let control = if confirm_limit || max_pages.is_none_or(|max| max as usize <= skipped) {
                PageLayoutControl::new(max_pages)
            } else {
                PageLayoutControl::for_geometry_discovery(max_pages)
            }
            .with_abort_check(self.inputs.abort_check);
            let control = if repeat_sides {
                control.with_page_sides()
            } else {
                control.with_cumulative_tail()
            };
            let laid_out = self.lay_out_steps(&steps, skipped, &control)?;
            if schedule.misses_the_lead(&laid_out) {
                return Ok(None); // cov:ignore: defensive; the lead page ends at a line or box edge, so the copy breaks there
            }
            let pages = self.resumed_pages(&laid_out[skipped..]);
            let resumed = self.resumed_geometries(&pages);
            let next_steps = schedule.steps(self.axis, &resumed);
            #[cfg(feature = "rendering-diagnostics")]
            {
                changed = !schedule_is_stable(
                    &next_steps[..next_steps.len().min(steps.len())],
                    &steps,
                    repeat_sides,
                );
                crate::rendering_diagnostics::record(|work| {
                    work.schedules
                        .push(crate::rendering_diagnostics::SchedulePass {
                            first_page: page,
                            pass,
                            predicted: steps.len() - skipped,
                            actual: pages.len(),
                            height_changed: changed,
                            input_bytes: None,
                            shadow: None,
                        })
                });
            }
            let stable = schedule_is_stable(&next_steps, &steps, repeat_sides);
            let truncated = control.page_limit_reached();
            if !stable || truncated {
                pass += 1;
                // Even the last discovery pass owes a strict check of a
                // truncated prefix. A strict pass cannot truncate again.
                confirm_limit = truncated && (stable || pass == MAX_SCHEDULE_PASSES);
                steps = next_steps;
                continue;
            }
            self.document.set_ifc_retain_paragraphs(false);
            let projection: Vec<_> = resumed
                .iter()
                .map(|geometry| (geometry.page_box, geometry.margins, geometry.content_insets))
                .collect();
            self.document.project_pages_with_control(
                &self.cascade,
                self.geometry.page_box,
                &pages,
                &projection,
                &PageLayoutControl::new(max_pages).with_abort_check(self.inputs.abort_check),
            )?; // cov:ignore: only a cancellation landing in this pass fails it; the first projection already met the same work limits
            return Ok(self.into_continuation(pages, resumed));
        }
        // cov:ignore: no fixture keeps a page schedule changing through every pass
        Ok(None)
    }

    /// Lay the copy out on pages with the page `steps`, all at the width of
    /// the resumed page, `skipped` of which come before it.
    fn lay_out_steps(
        &mut self,
        steps: &[f32],
        skipped: usize,
        control: &PageLayoutControl,
    ) -> Result<Vec<PageSlice>, LayoutError> {
        let widths = vec![self.axis.inline_size(self.geometry); steps.len()];
        let (page_steps, page_widths) = self.axis.layout_schedule(steps, &widths);
        layout_pages_with_options(
            &mut self.document,
            &self.cascade,
            self.geometry.page_box,
            raikiri_dom::PageLayoutOptions {
                page_steps,
                page_widths,
                images: Some(raikiri_dom::PageImageOptions {
                    resolver: self.inputs.resolver,
                    base_url: self.inputs.base_url,
                    media_context: self.inputs.media_context,
                }),
                control: Some(control),
            },
        )
        .map_err(|error| self.in_document_pages(error, skipped))
    }

    /// `error` with a page count of the whole document. The copy counts its
    /// pages from its own first page; a page limit is reported against the
    /// pages of the whole document.
    fn in_document_pages(&self, error: LayoutError, skipped: usize) -> LayoutError {
        match (error, self.inputs.max_pages) {
            (LayoutError::PageLimitExceeded { actual, .. }, Some(limit)) => {
                LayoutError::PageLimitExceeded {
                    limit,
                    actual: actual - skipped as u64 + self.resume.page as u64,
                }
            }
            (error, _) => error, // cov:ignore: other layout errors already name no page count
        }
    }

    /// The pages of the copy from the resumed one on, numbered from it.
    ///
    /// The resumed page keeps the type the earlier layout gave it, which the
    /// copy is laid out with. The copy cannot always tell that type: a box
    /// that the earlier layout saw open before the page start and go on onto
    /// the resumed page can set it, and the copy only sees the box go on.
    fn resumed_pages(&self, laid_out: &[PageSlice]) -> Vec<PageSlice> {
        laid_out
            .iter()
            .enumerate()
            .map(|(index, slice)| PageSlice {
                page_index: self.resume.page as u32 + index as u32,
                content_origin_y: slice.content_origin_y,
                page_name: if index == 0 {
                    self.slices[self.resume.page].page_name.clone()
                } else {
                    slice.page_name.clone()
                },
            })
            .collect()
    }

    /// The geometry of each of the resumed `pages`, which are numbered from
    /// the resumed page on.
    fn resumed_geometries(&self, pages: &[PageSlice]) -> Vec<ResolvedPageGeometry> {
        (self.inputs.page_geometries)(pages)
    }

    /// The copy as a continuation with its `pages`, unless the resumed page
    /// does not begin as the earlier layout's did.
    fn into_continuation(
        self,
        pages: Vec<PageSlice>,
        geometries: Vec<ResolvedPageGeometry>,
    ) -> Option<RelaidOut> {
        (self.starts_at_the_token() && self.has_the_content_before_it()).then(|| RelaidOut {
            continuation: Continuation {
                first_page: self.resume.page as u32,
                document: self.document,
                cascade: self.cascade,
                beside_floats: false,
            },
            pages,
            geometries,
            windowed: false,
        })
    }

    /// Whether the resumed page holds the token at the offset that the
    /// earlier layout had it at.
    fn starts_at_the_token(&self) -> bool {
        let resumed_offset = self
            .document
            .page_token_offset(self.resume.page as u32, self.resume.start.token);
        !resumed_offset
            .is_none_or(|offset| (offset - self.resume.start.offset).abs() > POSITION_TOLERANCE)
    }

    /// Whether the resumed page has the content before the token that the
    /// earlier layout had. The copy drops the forced breaks before the token,
    /// so content that the earlier layout kept on an earlier page, such as a
    /// float below the end of its block, can run onto the resumed page.
    /// Content can also move up onto the dropped lead page and be painted
    /// nowhere. Either way the page no longer starts with what it did.
    fn has_the_content_before_it(&self) -> bool {
        self.resume.content_before.is_none_or(|earlier| {
            let earlier: std::collections::HashSet<usize> = earlier.iter().copied().collect();
            let copy: std::collections::HashSet<usize> = self
                .document
                .page_content_before(
                    &self.cascade,
                    self.resume.page as u32,
                    self.resume.start.token,
                )
                .into_iter()
                .collect();
            copy == earlier
        })
    }
}

#[cfg(test)]
mod tests;
