//! Outer box shadows drawn from a precomputed image on raster backends, and
//! unblurred ones as filled shapes.
//!
//! The blurred rounded rectangle model is the one vello_cpu evaluates for
//! `fill_blurred_rounded_rect` (adapted from Raph Levien's `blurrr`
//! distance-field approximation). vello_cpu evaluates it for every pixel of
//! the inflated rectangle, with three scalar `powf` calls each, which makes
//! a large soft shadow the most expensive thing on a typical page. This
//! module samples the same model into a small image instead: four samples per
//! standard deviation, `powf` only where both coordinates fall in a corner
//! region, and, when the sample grid is symmetric, one quadrant reflected
//! into the others. [`ShadowImageScene`] wraps a raster scene and draws each
//! blurred shadow from such an image with a bilinear filter, kept in a small
//! per-thread cache so that the same shadow on another box or in the next
//! frame of an animation is not sampled again.
//!
//! Vector backends keep the analytic command: an image would make a PDF
//! larger and resolution-bound.

use anyrender::{Filter, Glyph, NormalizedCoord, PaintRef, PaintScene, RenderContext};
use kurbo::{Affine, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use std::cell::RefCell;
use std::collections::HashMap;
use std::{any::Any, sync::Arc};

/// The extent of the Gaussian kernel past the rectangle, in standard
/// deviations, matching the area vello_cpu paints for a blurred rectangle.
const KERNEL_EXTENT: f64 = 2.5;

/// The largest shadow image, in pixels, built instead of drawing the shadow
/// analytically. A raster backend copies an image each time it is drawn, so
/// past this size the analytic shadow, which only evaluates visible pixels,
/// is the better trade.
const MAX_SHADOW_IMAGE_PIXELS: u64 = 1 << 20;

/// The longest side of a shadow image, in pixels.
const MAX_SHADOW_IMAGE_SIDE: u32 = 4096;

/// The most bytes of shadow images one thread keeps between draws.
const CACHE_BYTES: usize = 16 << 20;

/// Image pixels per standard deviation. The blur leaves no detail finer
/// than this, and a bilinear filter between samples this far apart stays
/// within about half a color level of the model, so a wide shadow is kept as
/// a small image: building it, and the copy a raster backend makes of an
/// image it draws, scale with its pixels.
const SAMPLES_PER_STD_DEV: f64 = 4.0;

/// Shadows whose standard deviation is below this many device pixels are
/// drawn analytically: their painted area is little more than the box, and an
/// image would soften their edge.
const MIN_DEVICE_STD_DEV: f64 = 2.0;

/// What a shadow image depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShadowShape {
    /// The rectangle's width and height.
    pub(crate) width: f32,
    pub(crate) height: f32,
    /// The uniform corner radius.
    pub(crate) radius: f32,
    /// The Gaussian standard deviation.
    pub(crate) std_dev: f32,
}

impl ShadowShape {
    /// The key a cache stores this shape under.
    pub(crate) fn key(self) -> [u32; 4] {
        [
            self.width.to_bits(),
            self.height.to_bits(),
            self.radius.to_bits(),
            self.std_dev.to_bits(),
        ]
    }

    /// How far the painted area reaches past the rectangle on each side.
    pub(crate) fn extent(self) -> f64 {
        (KERNEL_EXTENT * f64::from(self.std_dev.max(1e-6))).ceil()
    }

    /// The distance from the image's edge to the rectangle's: the painted
    /// extent and a transparent pixel, which a padded image repeats outside
    /// its bounds.
    pub(crate) fn margin(self) -> f64 {
        self.extent() + 1.0
    }

    /// The image's size in whole pixels.
    pub(crate) fn image_size(self) -> (u32, u32) {
        let margin = self.margin();
        (
            (f64::from(self.width) + 2.0 * margin).ceil() as u32,
            (f64::from(self.height) + 2.0 * margin).ceil() as u32,
        )
    }
}

/// The coefficients of the blurred rounded rectangle model.
struct Model {
    exponent: f32,
    recip_exponent: f32,
    width: f32,
    height: f32,
    w: f32,
    h: f32,
    scale: f32,
    r1: f32,
    std_dev_inv: f32,
    min_edge: f32,
}

impl Model {
    fn new(shape: ShadowShape) -> Self {
        let width = shape.width;
        let height = shape.height;
        let radius = shape.radius.min(0.5 * width.min(height));
        let std_dev = shape.std_dev.max(1e-6);
        let min_edge = width.min(height);
        let rmax = 0.5 * min_edge;
        let r0 = radius.hypot(std_dev * 1.15).min(rmax);
        let r1 = radius.hypot(std_dev * 2.0).min(rmax);
        let exponent = 2.0 * r1 / r0;
        let std_dev_inv = std_dev.recip();
        // Pull in the long end, making the shape less eccentric.
        let delta = 1.25
            * std_dev
            * ((-(0.5 * std_dev_inv * width).powi(2)).exp()
                - (-(0.5 * std_dev_inv * height).powi(2)).exp());
        let w = width + delta.min(0.0);
        let h = height - delta.max(0.0);
        let scale = 0.5 * erf7(std_dev_inv * 0.5 * (w.max(h) - 0.5 * radius));
        Self {
            exponent,
            recip_exponent: exponent.recip(),
            width,
            height,
            w,
            h,
            scale,
            r1,
            std_dev_inv,
            min_edge,
        }
    }

    /// The distance term along x for a point `x` from the rectangle's left
    /// edge.
    fn x0(&self, x: f32) -> f32 {
        let x = x - 0.5 * self.width;
        self.r1 - (0.5 * self.w - x.abs())
    }

    fn y0(&self, y: f32) -> f32 {
        let y = y - 0.5 * self.height;
        self.r1 - (0.5 * self.h - y.abs())
    }

    /// The shadow's coverage for the distance terms of one point.
    fn coverage(&self, x0: f32, y0: f32) -> f32 {
        let x1 = x0.max(0.0);
        let y1 = y0.max(0.0);
        let d_pos = if x1 == 0.0 {
            y1
        } else if y1 == 0.0 {
            x1
        } else {
            (x1.powf(self.exponent) + y1.powf(self.exponent)).powf(self.recip_exponent)
        };
        let d_neg = x0.max(y0).min(0.0);
        let d = d_pos + d_neg - self.r1;
        self.scale * (erf7(self.std_dev_inv * (self.min_edge + d)) - erf7(self.std_dev_inv * d))
    }
}

/// The approximation of erf vello_cpu uses for blurred rectangles.
///
/// The input is clamped to `[-10, 10]` like vello's own version: erf is
/// already ±1 there, and larger inputs overflow the polynomial in `f32`.
fn erf7(x: f32) -> f32 {
    let x = x.clamp(-10.0, 10.0) * core::f32::consts::FRAC_2_SQRT_PI;
    let xx = x * x;
    let x = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
    x / (1.0 + x * x).sqrt()
}

/// Straight-alpha RGBA pixels of a shadow of `shape` in `color`, sized
/// [`ShadowShape::image_size`], sampled at pixel centers.
fn shadow_pixels(shape: ShadowShape, color: [u8; 4]) -> Option<Vec<u8>> {
    let (width, height) = shape.image_size();
    if width.max(height) > MAX_SHADOW_IMAGE_SIDE
        || u64::from(width) * u64::from(height) > MAX_SHADOW_IMAGE_PIXELS
    {
        return None;
    }
    let model = Model::new(shape);
    let margin = shape.margin() as f32;
    let extent = shape.extent() as f32;
    let (w, h) = (width as usize, height as usize);
    // Pixels past the painted extent stay transparent.
    let inside = |at: f32, size: f32| at >= -extent && at <= size + extent;
    let xs: Vec<Option<f32>> = (0..w)
        .map(|i| {
            let x = i as f32 + 0.5 - margin;
            inside(x, shape.width).then(|| model.x0(x))
        })
        .collect();
    let ys: Vec<Option<f32>> = (0..h)
        .map(|j| {
            let y = j as f32 + 0.5 - margin;
            inside(y, shape.height).then(|| model.y0(y))
        })
        .collect();
    let alpha = f32::from(color[3]);
    let mut rgba = vec![0u8; w * h * 4];
    // The model is symmetric about both center lines; when the pixel grid
    // is too, each row is evaluated up to its middle and each row of the
    // bottom half copies one of the top half.
    let mirror_cols = (0..w).all(|i| xs[i] == xs[w - 1 - i]);
    let mirror_rows = (0..h).all(|j| ys[j] == ys[h - 1 - j]);
    let cols = if mirror_cols { w.div_ceil(2) } else { w };
    let rows = if mirror_rows { h.div_ceil(2) } else { h };
    let mut row = vec![0u8; w];
    for (j, &y0) in ys.iter().enumerate().take(rows) {
        for (i, &x0) in xs.iter().enumerate().take(cols) {
            let value = match (x0, y0) {
                (Some(x0), Some(y0)) => {
                    (model.coverage(x0, y0) * alpha).round().clamp(0.0, 255.0) as u8
                }
                _ => 0,
            };
            row[i] = value;
            if mirror_cols {
                row[w - 1 - i] = value;
            }
        }
        let targets = if mirror_rows { [j, h - 1 - j] } else { [j, j] };
        for target in targets {
            let out = &mut rgba[target * w * 4..(target + 1) * w * 4];
            for (pixel, value) in out.chunks_exact_mut(4).zip(&row) {
                pixel.copy_from_slice(&[color[0], color[1], color[2], *value]);
            }
        }
    }
    Some(rgba)
}

/// Shadow images built on this thread, shared by every scene that draws
/// through [`ShadowImageScene`] on it.
#[derive(Default)]
struct ShadowCache {
    images: HashMap<([u32; 4], [u8; 4]), peniko::ImageBrush>,
    bytes: usize,
}

thread_local! {
    static SHADOW_CACHE: RefCell<ShadowCache> = RefCell::default();
}

/// The image brush of a shadow of `shape` in `color`, or `None` when it is
/// too large to keep as an image.
fn shadow_brush(shape: ShadowShape, color: [u8; 4]) -> Option<peniko::ImageBrush> {
    let key = (shape.key(), color);
    if let Some(brush) = SHADOW_CACHE.with_borrow(|cache| cache.images.get(&key).cloned()) {
        return Some(brush);
    }
    let pixels = shadow_pixels(shape, color)?;
    let (width, height) = shape.image_size();
    let bytes = pixels.len();
    let brush = peniko::ImageBrush::new(peniko::ImageData {
        data: peniko::Blob::new(Arc::new(pixels)),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::Alpha,
        width,
        height,
    });
    SHADOW_CACHE.with_borrow_mut(|cache| {
        // Dropping everything keeps the bound simple; an animation refills
        // the few shadows it draws on its next frame.
        if cache.bytes + bytes > CACHE_BYTES {
            cache.images.clear();
            cache.bytes = 0;
        }
        cache.bytes += bytes;
        cache.images.insert(key, brush.clone());
    });
    Some(brush)
}

/// The resolution, in image pixels per unit of the shadow's own space, at
/// which a shadow drawn through `transform` is rasterized: at least one, and
/// otherwise the transform's scale rounded up to a half, so that a scale
/// animation reuses its images while it stays within a step.
fn image_resolution(transform: Affine) -> f64 {
    let scale = transform.determinant().abs().sqrt();
    if !scale.is_finite() || scale <= 1.0 {
        1.0
    } else {
        (scale * 2.0).ceil() / 2.0
    }
}

/// A raster scene that draws blurred box shadows from cached images instead
/// of evaluating the blur model for every pixel.
pub struct ShadowImageScene<'a, S> {
    scene: &'a mut S,
}

impl<'a, S: PaintScene> ShadowImageScene<'a, S> {
    /// Wrap `scene`, a scene that rasterizes what is drawn into it.
    pub fn new(scene: &'a mut S) -> Self {
        Self { scene }
    }

    /// Draw the shadow from an image, or return `false` when it is better
    /// drawn analytically.
    fn draw_shadow_image(
        &mut self,
        transform: Affine,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
    ) -> bool {
        let rect = rect.abs();
        let device_scale = transform.determinant().abs().sqrt();
        if !rect.is_finite()
            || rect.width() <= 0.0
            || rect.height() <= 0.0
            || !radius.is_finite()
            || matches!(
                (std_dev * device_scale).partial_cmp(&MIN_DEVICE_STD_DEV),
                None | Some(std::cmp::Ordering::Less)
            )
        {
            return false;
        }
        let resolution = image_resolution(transform).min(SAMPLES_PER_STD_DEV / std_dev);
        let shape = ShadowShape {
            width: (rect.width() * resolution) as f32,
            height: (rect.height() * resolution) as f32,
            radius: (radius.max(0.0) * resolution) as f32,
            std_dev: (std_dev * resolution) as f32,
        };
        let Some(brush) = shadow_brush(shape, color.to_rgba8().to_u8_array()) else {
            return false;
        };
        let margin = shape.margin();
        let (width, height) = shape.image_size();
        let place = transform
            * Affine::translate((rect.x0, rect.y0))
            * Affine::scale(resolution.recip())
            * Affine::translate((-margin, -margin));
        self.scene.fill(
            Fill::NonZero,
            place,
            brush.as_ref(),
            None,
            &Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        );
        true
    }
}

impl<S: RenderContext> RenderContext for ShadowImageScene<'_, S> {
    fn try_register_custom_resource(
        &mut self,
        resource: Box<dyn Any>,
    ) -> Result<anyrender::ResourceId, anyrender::RegisterResourceError> {
        self.scene.try_register_custom_resource(resource)
    }
    fn unregister_resource(&mut self, resource_id: anyrender::ResourceId) {
        self.scene.unregister_resource(resource_id);
    }
    fn renderer_specific_context(&self) -> Option<Box<dyn Any>> {
        self.scene.renderer_specific_context()
    }
}

// `append_scene` keeps the trait's default, which replays a recorded scene
// through the methods below so that its shadows are drawn from images too.
impl<S: PaintScene> PaintScene for ShadowImageScene<'_, S> {
    fn reset(&mut self) {
        self.scene.reset();
    }
    fn push_layer(
        &mut self,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        self.scene
            .push_layer(blend, alpha, transform, clip, filter, backdrop_filter);
    }
    fn push_clip_layer(&mut self, transform: Affine, clip: &impl Shape) {
        self.scene.push_clip_layer(transform, clip);
    }
    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }
    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
    ) {
        self.scene
            .stroke(style, transform, brush, brush_transform, shape);
    }
    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
    ) {
        self.scene
            .fill(style, transform, brush, brush_transform, shape);
    }
    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        hint: bool,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
    ) {
        self.scene.draw_glyphs(
            font,
            font_size,
            hint,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
        );
    }
    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        rect: Rect,
        brush: Color,
        radius: f64,
        std_dev: f64,
    ) {
        if std_dev <= 0.0 {
            // An unblurred shadow is a plain rounded rectangle, filled with
            // antialiased edges as any other shape; the blurred model draws
            // its edge hard.
            let shape = kurbo::RoundedRect::from_rect(rect, radius.max(0.0));
            self.scene
                .fill(Fill::NonZero, transform, brush, None, &shape);
        } else if !self.draw_shadow_image(transform, rect, brush, radius, std_dev) {
            self.scene
                .draw_box_shadow(transform, rect, brush, radius, std_dev);
        }
    }
}

#[cfg(test)]
mod tests;
