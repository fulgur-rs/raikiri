//! [`FrameRenderer`]: rasterize many frames of one page size into caller
//! buffers.
//!
//! [`PageScene::rasterize`] suits a one-off snapshot: it builds a fresh
//! vello_cpu render context, rasterizes, and encodes a PNG. A caller that
//! streams frames, for example to a video encoder, would pay all three costs
//! on every frame.
//!
//! A `FrameRenderer` keeps one render context for its lifetime and writes
//! straight (not premultiplied) RGBA8 into a buffer the caller owns. The
//! pixels are the ones [`PageScene::rasterize`] would encode into its PNG.
//! Every frame is rasterized on the thread that calls
//! [`FrameRenderer::render`], so several renderers can run side by side.
//! This holds while nothing in the build turns on the `multithreading`
//! feature of `anyrender_vello_cpu`, which would hand rasterization to
//! worker threads instead.

use anyrender::ImageRenderer;
use anyrender_vello_cpu::{VelloCpuImageRenderer, VelloCpuScenePainter};
use raikiri_dom::Document;
use raikiri_style::CascadeResult;
use raikiri_traits::{PageBox, RenderError};

use crate::PageScene;
use crate::raster_budget::{RasterBufferBudget, RasterBufferSize};

/// A reusable rasterizer for frames of one page size.
///
/// ```no_run
/// use raikiri::{CascadeResult, Document, FrameRenderer, PageBox, RenderError, build_page_scene};
///
/// // `frames` holds documents laid out for `page_box`, for example one per
/// // animation time; `page_box` comes from their `@page { size }`.
/// fn encode(page_box: PageBox, frames: &[(Document, CascadeResult)]) -> Result<(), RenderError> {
///     let mut renderer = FrameRenderer::new(page_box)?;
///     let mut rgba = vec![0; renderer.buffer_len()];
///     for (dom, cascade) in frames {
///         let scene = build_page_scene(dom, cascade, page_box);
///         renderer.render(&scene, dom, cascade, &mut rgba)?;
///         // Hand `rgba` to the encoder.
///     }
///     Ok(())
/// }
/// ```
pub struct FrameRenderer {
    renderer: VelloCpuImageRenderer,
    page_box: PageBox,
    size: RasterBufferSize,
}

impl FrameRenderer {
    /// Create a renderer for frames of `page_box`.
    ///
    /// # Errors
    /// Returns `RenderError::Configuration` for non-finite or non-positive
    /// dimensions and `RenderError::LimitExceeded` when the page exceeds the
    /// raster edge or byte budget [`PageScene::rasterize`] uses.
    pub fn new(page_box: PageBox) -> Result<Self, RenderError> {
        let size = RasterBufferBudget::new().reserve_page_box(page_box)?;
        Ok(Self {
            renderer: VelloCpuImageRenderer::new(size.width(), size.height()),
            page_box,
            size,
        })
    }

    /// Frame width in pixels.
    pub fn width(&self) -> u32 {
        self.size.width()
    }

    /// Frame height in pixels.
    pub fn height(&self) -> u32 {
        self.size.height()
    }

    /// The length in bytes of the buffer [`Self::render`] writes:
    /// `width * height * 4`.
    pub fn buffer_len(&self) -> usize {
        self.size.width() as usize * self.size.height() as usize * 4
    }

    /// Rasterize one frame into `rgba` as straight RGBA8, row by row from
    /// the top left. The pixels equal those of [`PageScene::rasterize`] for
    /// the same inputs.
    ///
    /// `scene`, `dom` and `cascade` follow the contract of
    /// [`PageScene::rasterize`]: `dom` has been laid out against `cascade`
    /// for this renderer's page box. A document laid out for another page
    /// size is painted on this renderer's page box without an error.
    ///
    /// # Errors
    /// Returns `RenderError::Configuration` when `rgba` is not
    /// [`Self::buffer_len`] bytes long, and any error painting the page
    /// returns. After a painting error `rgba` holds an unspecified,
    /// partly painted frame.
    pub fn render(
        &mut self,
        scene: &PageScene,
        dom: &Document,
        cascade: &CascadeResult,
        rgba: &mut [u8],
    ) -> Result<(), RenderError> {
        let page_box = self.page_box;
        let content_origin_y = scene.content_origin_y;
        self.render_with(rgba, |painter| {
            raikiri_paint::paint_single_page_with_origin(
                painter,
                dom,
                cascade,
                page_box,
                content_origin_y,
            )
        })
    }

    /// Like [`Self::render`], but draws `<img>` pixels from `pixel_source`,
    /// as [`PageScene::rasterize_with_images`] does. Like that method, it
    /// paints the first page of the flow, so it takes no [`PageScene`].
    ///
    /// # Errors
    /// The same as [`Self::render`].
    pub fn render_with_images(
        &mut self,
        dom: &Document,
        cascade: &CascadeResult,
        pixel_source: &dyn raikiri_traits::ImagePixelSource,
        rgba: &mut [u8],
    ) -> Result<(), RenderError> {
        let page_box = self.page_box;
        self.render_with(rgba, |painter| {
            raikiri_paint::paint_single_page_with_images(
                painter,
                dom,
                cascade,
                page_box,
                pixel_source,
            )
        })
    }

    fn render_with(
        &mut self,
        rgba: &mut [u8],
        paint: impl FnOnce(
            &mut raikiri_paint::ShadowImageScene<'_, VelloCpuScenePainter>,
        ) -> Result<(), RenderError>,
    ) -> Result<(), RenderError> {
        if rgba.len() != self.buffer_len() {
            return Err(RenderError::Configuration(format!(
                "frame buffer holds {} bytes; a {}x{} frame needs {}",
                rgba.len(),
                self.width(),
                self.height(),
                self.buffer_len(),
            )));
        }
        // The render context keeps what was drawn into it until reset, so
        // each frame starts from an empty one.
        self.renderer.reset();
        let mut painted = Ok(());
        // Blurred shadows are drawn from cached images on raster output.
        self.renderer.render(
            |painter| painted = paint(&mut raikiri_paint::ShadowImageScene::new(painter)),
            rgba,
        );
        painted?;
        demultiply(rgba);
        Ok(())
    }
}

/// Convert premultiplied RGBA8 to straight RGBA8 in place, rounding the
/// way `tiny_skia::Pixmap::take_demultiplied` does for PNG output.
fn demultiply(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = pixel[3];
        if alpha == u8::MAX {
            continue;
        }
        let alpha = f64::from(alpha) / 255.0;
        for channel in &mut pixel[..3] {
            *channel = (f64::from(*channel) / alpha + 0.5) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
