//! raikiri-paint — Document + CascadeResult → anyrender::PaintScene walker.
//!
//! This crate follows the refutation in docs/feasibility-report.md §3.4:
//! it consumes `impl anyrender::PaintScene` directly, without a bridge trait.
//! It currently handles one A4 page, text glyphs, CSS Text Decoration Level 3
//! (line/style/color), text shadows, horizontal emphasis, outer box shadows,
//! and element background and border painting.
//!
//! ## Contract
//!
//! - `document` must be post-layout after `layout_single_page` returns
//!   (Node.layout() and the paragraph lines have been populated).
//! - `cascade.computed.len() == document.node_count()` (caller responsibility).
//! - The caller must call `scene.reset()` (as in blitz-paint).
//! - Counter snapshots come from [`Document::shared_compact_counter_snapshots`], built
//!   once per document and cascade and shared by every page slice. Exceeding
//!   their limit returns `RenderError::LimitExceeded` before commands are
//!   emitted.

#![allow(rustdoc::private_intra_doc_links)]
use anyrender::PaintScene;
use raikiri_dom::Document;
use raikiri_style::CascadeResult;
use raikiri_traits::PageBox;

use crate::page_layers::PageLayers;

/// One custom-highlight range over a text node.
///
/// Offsets are UTF-8 byte boundaries in the DOM text node. The JS runtime
/// converts its UTF-16 Range offsets before transferring live selections to
/// the renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHighlightRange {
    /// Name used by the matching `::highlight(name)` rule.
    pub name: String,
    /// DOM arena index of the selected text node.
    pub node: usize,
    /// Inclusive UTF-8 byte offset into the text node.
    pub start_byte: usize,
    /// Exclusive UTF-8 byte offset into the text node.
    pub end_byte: usize,
}

mod backdrop_raster;
mod bevel;
pub mod border;
mod capture;
mod column_rules;
#[allow(
    dead_code,
    reason = "no caller until the paint walk dispatches ifc roots"
)]
mod emphasis;
mod filter_raster;
#[cfg(any(test, feature = "generated-image-diagnostics"))]
#[doc(hidden)]
pub mod generated_image_diagnostics; // cov:ignore: module declaration has no executable coverage mapping.
mod ifc_text;
mod page_layers;
mod shadow_raster;
pub use shadow_raster::ShadowImageScene;
mod standalone_text;
mod text;
mod transform;
mod walk;

/// Paint Document + CascadeResult onto one A4 (or specified PageBox) page.
///
/// # Call order
/// 1. `walk::paint_page_background` — fill the paper with the page background.
/// 2. `walk::paint_page_margin_boxes` — the page-margin boxes with a negative
///    `z-index`, which go behind the document canvas (CSS Page 3 §3.1).
/// 3. `walk::paint_canvas_background` — fill the canvas background.
/// 4. The page border and outline.
/// 5. `walk::paint_document` — walk from the body in DFS order, painting element
///    backgrounds/borders and text-node glyphs/decorations.
/// 6. `walk::paint_page_margin_boxes` — the remaining page-margin boxes, in
///    front of the document.
///
/// # Non-goals (current scope)
/// - Multi-page pagination
/// - Inset `box-shadow` painting and exact per-corner shadow radius geometry
///   (outer shadows already emit blur and spread through the scene backend)
/// - CSS Text Decoration Level 4 features (skip-ink / skip-spaces, thickness,
///   and vertical emphasis)
/// - Scrollbar painting for `overflow: scroll` / `auto` — descendants are
///   clipped, but scrollbar geometry and painting remain out of scope.
/// - z-index / stacking context
/// - CSS 3D transforms
/// - DPI scaling (planned as a separate `paint_single_page_scaled` function)
///
/// # Errors
///
/// Returns `RenderError::LimitExceeded` with
/// `LimitKind::CounterSnapshots` when the estimated counter snapshot cost
/// exceeds [`raikiri_dom::MAX_COUNTER_SNAPSHOT_ESTIMATED_BYTES`].
/// The check runs before this function emits scene commands.
///
/// # Panics
///
/// - (debug builds only) `cascade.computed.len() != document.node_count()` —
///   violates the caller-responsibility contract in this crate's module docs,
///   `## Contract` (`cascade` and `document` do not come from the same `cascade()`
///   call). Release builds omit this `debug_assert!`. Their behavior depends
///   on the direction of the mismatch: if the computed length is less than
///   `document.node_count()`, a raw-index site in `walk::paint_document` or
///   [`crate::ifc_text::draw_ifc_lines_with_resources`] (`cascade.computed[node_id]`) eventually panics
///   with "index out of bounds". If it is greater, the indices stay in bounds,
///   so painting completes without a panic while silently using computed
///   values from another document.
///
pub fn paint_single_page(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin(scene, document, cascade, page_box, 0.0)
}

/// Paint one page from a document whose block flow may span several pages.
///
/// `content_origin_y` is the page's origin in the shared body-content layout.
/// The paper background is emitted at local `(0, 0)`; document boxes are
/// translated by the origin before the normal walk.  This lets callers render
/// independent page buffers without cloning the DOM or repainting another
/// page's content into the current one.
///
/// Without the number of pages, an auto-height root element is taken to end
/// with this page, so canvas images sized or placed against its height can
/// differ from page to page. Callers that know the page count should use
/// [`paint_single_page_with_origin_and_page`].
pub fn paint_single_page_with_origin(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        0,
        1,
        false,
    )
}

/// Paint one page with the page-counter context used by generated margin-box
/// content.
///
/// `page_index` is zero based and `page_count` is the final number of pages.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        None,
    )
}

/// Paint one page while supplying the increment from the paired page side.
///
/// This optional context keeps parity-sensitive page counters stateful.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        None,
        // No explicit width: fixed boxes resolve against this page's
        // page area, the containing block layout uses.
        f32::NAN,
        None,
        &[],
        None,
    )
}

/// Paint one page while filtering boxes whose computed named page differs from
/// the page slice being rendered.
///
/// Provide the slice's selected page name so a named class-A box is not painted
/// once on the preceding anonymous slice.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context_named(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        // No explicit width: fixed boxes resolve against this page's
        // page area, the containing block layout uses.
        f32::NAN,
        None,
        &[],
        None,
    )
}

/// Paint a named-page slice while using an explicit width for the
/// `position: fixed` containing block.
///
/// `fixed_page_width` is the width of the page area layout placed fixed boxes
/// against: the first page's paper width minus its margins, border and
/// padding. A non-finite or non-positive value falls back to this page's page
/// area. Named pages may change the paper width after a fixed box has been laid out.
/// This entry point keeps that fixed containing block stable.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
    fixed_page_width: f32,
) -> Result<(), raikiri_traits::RenderError> {
    // cov:ignore: signature line has no executable coverage mapping.
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        fixed_page_width,
        None,
        &[],
        None,
    )
}

/// Named-page slice paint entry point with a resolved image pixel source.
///
/// The layout caller must resolve replaced-element intrinsic sizes before
/// invoking this function. The same resolver cache can then provide decoded
/// pixels for both `<img>` and CSS `background-image` URLs.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_images(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
    fixed_page_width: f32,
    pixel_source: &dyn raikiri_traits::ImagePixelSource,
) -> Result<(), raikiri_traits::RenderError> {
    // cov:ignore: signature line has no executable coverage mapping.
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        fixed_page_width,
        Some(pixel_source),
        &[],
        None,
    )
}

/// Named-page paint entry point with custom text-highlight ranges.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
    fixed_page_width: f32,
    custom_highlights: &[TextHighlightRange],
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        fixed_page_width,
        None,
        custom_highlights,
        None,
    )
}

/// Named-page paint entry point with both resolved images and text highlights.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_images_and_highlights(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
    fixed_page_width: f32,
    pixel_source: &dyn raikiri_traits::ImagePixelSource,
    custom_highlights: &[TextHighlightRange],
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        fixed_page_width,
        Some(pixel_source),
        custom_highlights,
        None,
    )
}

/// Paint one named page using shared, page-aware margin values.
///
/// Build `margin_values` with [`raikiri_dom::MarginBoxNamedValues::with_page_index`]
/// from the actual projected documents for the entire page sequence. Use a
/// separate value table for each document/cascade pair, sharing only its index.
/// This handles width-changing continuations and avoids rebuilding placement
/// for every page. The older entry points infer placement from their one
/// document (or its unfragmented single-page geometry); they cannot reconstruct
/// pages laid out in other continuation documents and rescan placement per call.
#[allow(clippy::too_many_arguments)]
pub fn paint_single_page_with_margin_values(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<&str>,
    fixed_page_width: f32,
    pixel_source: Option<&dyn raikiri_traits::ImagePixelSource>,
    custom_highlights: &[TextHighlightRange],
    margin_values: &raikiri_dom::MarginBoxNamedValues,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_origin_and_page_context_impl(
        scene,
        document,
        cascade,
        page_box,
        content_origin_y,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        Some(active_page_name),
        fixed_page_width,
        pixel_source,
        custom_highlights,
        Some(margin_values),
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_single_page_with_origin_and_page_context_impl(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    page_index: u32,
    page_count: u32,
    page_is_left: bool,
    paired_page_increment: Option<i32>,
    active_page_name: Option<Option<&str>>,
    fixed_page_width: f32,
    pixel_source: Option<&dyn raikiri_traits::ImagePixelSource>,
    custom_highlights: &[TextHighlightRange],
    margin_values: Option<&raikiri_dom::MarginBoxNamedValues>,
) -> Result<(), raikiri_traits::RenderError> {
    debug_assert_cascade_matches_document(document, cascade);
    if root_generates_no_box(cascade) {
        walk::paint_blank_paper(scene, page_box);
        return Ok(());
    }
    let counter_snapshots = shared_compact_counter_snapshots(document, cascade)?;
    let image_cache = walk::ImageBrushCache::for_document(document)
        .with_device_scale(cascade.border_width_device_scale());
    let layers = PageLayers::new(document, cascade, page_box, pixel_source);
    let root = raikiri_dom::root_box(document, cascade, page_box, content_origin_y, page_count);
    let mut warnings = Vec::new();
    let margin_boxes = walk::layout_page_margin_boxes(
        document,
        cascade,
        page_box,
        page_index,
        page_count,
        page_is_left,
        paired_page_increment,
        margin_values,
    );
    let (behind, in_front) = walk::split_margin_boxes_by_layer(&margin_boxes);
    backdrop_raster::mark_page(scene, cascade);
    layers.paint_behind_document(scene, &image_cache, &mut warnings, behind, root.as_ref());
    if let Some(transform) = root_content_transform(root.as_ref()) {
        let scene = &mut transform::TransformScene { scene, transform };
        if let Some(pixel_source) = pixel_source {
            walk::paint_document_with_images_and_warnings(
                &image_cache,
                scene,
                document,
                cascade,
                &counter_snapshots,
                page_box,
                content_origin_y,
                active_page_name,
                fixed_page_width,
                pixel_source,
                &mut warnings,
                custom_highlights,
                transform,
            );
        } else {
            walk::paint_document(
                &image_cache,
                scene,
                document,
                cascade,
                &counter_snapshots,
                page_box,
                content_origin_y,
                active_page_name,
                fixed_page_width,
                custom_highlights,
                transform,
            );
        }
    }
    layers.paint_in_front_of_document(scene, &image_cache, &mut warnings, in_front);
    Ok(())
}

/// Check that `cascade` and `document` meet the module doc's `## Contract`
/// (`cascade.computed.len() == document.node_count()`).
///
/// The walker (`walk::paint_document` / `ifc_text::draw_ifc_lines_with_resources`)
/// has several raw-index reads of `cascade.computed[node_id]`. Without a check
/// at the entry point, a violation produces a different panic depending on
/// which raw-index site is reached first (a generic "index out of bounds"). A
/// failure here names the contract instead. Every function that paints a page
/// calls this first.
fn debug_assert_cascade_matches_document(document: &Document, cascade: &CascadeResult) {
    debug_assert!(
        cascade.computed.len() == document.node_count(),
        "cascade.computed.len() ({}) must equal document.node_count() ({}) — \
         violates this crate's module doc \"## Contract\": `cascade` and \
         `document` must come from the same `cascade()` call over the same \
         `document` (caller responsibility, not checked outside debug builds)",
        cascade.computed.len(),
        document.node_count(),
    );
}

/// The document's shared counter snapshots, or the paint error for a document
/// whose snapshots exceed their memory limit.
fn shared_compact_counter_snapshots(
    document: &Document,
    cascade: &CascadeResult,
) -> Result<std::sync::Arc<raikiri_dom::CompactCounterSnapshots>, raikiri_traits::RenderError> {
    document
        .shared_compact_counter_snapshots(cascade)
        .map_err(|error| raikiri_traits::RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::CounterSnapshots,
            limit: error.limit,
            actual: error.actual,
        })
}

/// One step of the body walk, recorded in paint order.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub enum PaintTraceEvent {
    /// An overflow clip on the padding box: `[x0, y0, x1, y1]` in page px.
    PushOverflowClip(usize, [f64; 4]),
    /// A multicol or fragmentainer clip.
    PushFragmentainerClip(usize),
    PopClip,
    PushOpacity(usize, f32),
    PopOpacity,
    /// The element's own box (background, border, shadow, outline).
    Box(usize),
    /// The content of a replaced element (`<img>`, `<canvas>`, inline `<svg>`).
    Replaced(usize),
    /// The lines of a paragraph root, or an anonymous cell's real source owner.
    Text(usize),
}

/// Walk the body as the painter does and return the steps in paint order,
/// drawing into a discarded scene.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn trace_paint_order(
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    content_origin_y: f32,
    active_page_name: Option<Option<&str>>,
) -> Result<Vec<PaintTraceEvent>, raikiri_traits::RenderError> {
    // A root with `display: none` paints nothing beyond blank paper.
    if root_generates_no_box(cascade) {
        return Ok(Vec::new());
    }
    let counter_snapshots = shared_compact_counter_snapshots(document, cascade)?;
    let mut scene = anyrender::Scene::new();
    let mut warnings = Vec::new();
    let mut events = Vec::new();
    walk::paint_document_impl(
        &crate::walk::ImageBrushCache::for_document(document)
            .with_device_scale(cascade.border_width_device_scale()),
        &mut scene,
        document,
        cascade,
        &counter_snapshots,
        page_box,
        content_origin_y,
        active_page_name,
        f32::NAN,
        None,
        &mut warnings,
        &[],
        kurbo::Affine::IDENTITY,
        Some(&mut events),
    );
    Ok(events)
}

/// Like [`paint_single_page`], but reads decoded `<img>` pixels from
/// `pixel_source` and actually paints them.
///
/// The name is `_with_images`, not `_with_resolver`, because painting receives
/// an `ImagePixelSource` (access to decoded pixels), not a `ReplacedResolver`
/// (which resolves intrinsic sizes and may fetch/decode in the process).
/// Resolution has already happened before layout
/// (`raikiri_dom::layout_single_page_with_resolver`).
pub fn paint_single_page_with_images(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    pixel_source: &dyn raikiri_traits::ImagePixelSource,
) -> Result<(), raikiri_traits::RenderError> {
    paint_single_page_with_images_and_warnings(scene, document, cascade, page_box, pixel_source)
        .map(|_| ())
}

/// [`paint_single_page_with_images`] plus non-fatal image rasterization
/// warnings for visible elements whose source metadata was available.
pub fn paint_single_page_with_images_and_warnings(
    scene: &mut impl PaintScene,
    document: &Document,
    cascade: &CascadeResult,
    page_box: PageBox,
    pixel_source: &dyn raikiri_traits::ImagePixelSource,
) -> Result<Vec<raikiri_traits::RenderWarning>, raikiri_traits::RenderError> {
    debug_assert_cascade_matches_document(document, cascade);
    if root_generates_no_box(cascade) {
        walk::paint_blank_paper(scene, page_box);
        return Ok(Vec::new());
    }
    let counter_snapshots = shared_compact_counter_snapshots(document, cascade)?;
    // Single-page only (no pagination integration, see this crate's design
    // non-goals) — mirrors `paint_single_page`'s own single-page defaults
    // (page 0 of 1, no named-page filtering, unpaired) rather than joining
    // the `paint_single_page_with_origin_and_page_context*` chain.
    let image_cache = walk::ImageBrushCache::for_document(document)
        .with_device_scale(cascade.border_width_device_scale());
    let layers = PageLayers::new(document, cascade, page_box, Some(pixel_source));
    let root = raikiri_dom::root_box(document, cascade, page_box, 0.0, 1);
    let mut warnings = Vec::new();
    // The margin boxes are laid out for page 0 of 1 and layered as in
    // `paint_single_page_with_origin_and_page_context_impl`.
    let margin_boxes =
        walk::layout_page_margin_boxes(document, cascade, page_box, 0, 1, false, None, None);
    let (behind, in_front) = walk::split_margin_boxes_by_layer(&margin_boxes);
    backdrop_raster::mark_page(scene, cascade);
    layers.paint_behind_document(scene, &image_cache, &mut warnings, behind, root.as_ref());
    if let Some(transform) = root_content_transform(root.as_ref()) {
        walk::paint_document_with_images_and_warnings(
            &image_cache,
            &mut transform::TransformScene { scene, transform },
            document,
            cascade,
            &counter_snapshots,
            page_box,
            0.0,
            None,
            // No explicit width: fixed boxes resolve against this page's
            // page area, the containing block layout uses.
            f32::NAN,
            pixel_source,
            &mut warnings,
            &[],
            transform,
        );
    }
    layers.paint_in_front_of_document(scene, &image_cache, &mut warnings, in_front);
    Ok(warnings)
}

#[cfg(test)]
mod tests;

/// The transform the document's boxes paint through: the `transform` of the
/// root element's box `root`, which moves the whole canvas (CSS Transforms 1
/// §6), or the identity. `None` when that transform is singular, so the root
/// and its content are not rendered.
fn root_content_transform(root: Option<&raikiri_dom::RootBox>) -> Option<kurbo::Affine> {
    let Some(transform) = root.and_then(|root| root.transform) else {
        return Some(kurbo::Affine::IDENTITY);
    };
    let matrix = transform::affine(transform);
    transform::is_invertible(matrix).then_some(matrix)
}

/// Whether the root element is `display: none`, so the document generates
/// no boxes at all. Such a document prints as blank paper: the page
/// background, border and margin boxes are not drawn either, as browsers
/// do when printing it.
fn root_generates_no_box(cascade: &CascadeResult) -> bool {
    cascade.root_element_computed().display == raikiri_style::property::DisplayValue::None
}
