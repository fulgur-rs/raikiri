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
//! A raster backend fills an image pixel several times slower than a
//! gradient pixel, so when the image is placed without rotation or skew only
//! its four corners are drawn from it: between them every row (or column)
//! repeats one profile, which a linear gradient draws.
//!
//! Vector backends keep the analytic command: an image would make a PDF
//! larger and resolution-bound.
//!
//! [`ShadowImageScene`] also draws the layers pushed with a filter: it
//! records their content, renders it to an image and runs the filter over
//! it (see the `filter_raster` module).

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
    images: HashMap<([u32; 4], [u8; 4]), CachedShadow>,
    bytes: usize,
}

/// A shadow image and the bands of it that gradients can draw.
#[derive(Clone)]
struct CachedShadow {
    brush: peniko::ImageBrush,
    slices: Option<Arc<ShadowSlices>>,
}

/// The rows and columns of a shadow image that repeat one profile.
///
/// Away from the corners a blurred rectangle varies across its edges only:
/// every row of the band from `top` to `bottom` is the same, and so is every
/// column from `left` to `right`. Inside those bands, a gradient along the
/// repeated profile draws what the image's bilinear filter draws, and a
/// gradient fill costs a fraction of an image fill; only the four corners
/// need the image.
struct ShadowSlices {
    /// The first and last image rows equal to the middle row.
    top: u32,
    bottom: u32,
    /// The first and last image columns equal to the middle column.
    left: u32,
    right: u32,
    /// The middle row's profile across the left and right edges.
    row: ProfileHalves,
    /// The middle column's profile across the top and bottom edges.
    column: ProfileHalves,
}

/// A profile drawn as two gradients, one over each edge.
///
/// A gradient looks its colors up in a table of at most a few thousand
/// entries spread over its length, without interpolating between entries,
/// so a gradient as long as a wide box would step visibly across a sharp
/// edge. Each gradient spans one edge, up to where the profile reaches the
/// value it holds across the middle, and pads that value past its end.
struct ProfileHalves {
    /// The gradient that holds from the profile's start to `split`.
    start: peniko::Gradient,
    /// The gradient that holds from `split` to the profile's end.
    end: peniko::Gradient,
    /// Where the two meet, in image pixels from the profile's start.
    split: f64,
    /// Bytes the gradients' stops take.
    bytes: usize,
}

impl ProfileHalves {
    /// The halves of `values`, the alpha of each image pixel along an
    /// image row (`horizontal`) or column, in `color`.
    fn new(values: &[u8], horizontal: bool, color: [u8; 4]) -> Self {
        let len = values.len();
        let mid = len / 2;
        let middle = values[mid];
        let run_start = (0..mid)
            .rev()
            .take_while(|i| values[*i] == middle)
            .last()
            .unwrap_or(mid);
        let run_end = (mid + 1..len)
            .take_while(|i| values[*i] == middle)
            .last()
            .unwrap_or(mid);
        // Each half takes two samples past the middle, so the bilinear
        // filter's value is exact on both sides of the split even once it
        // is moved to a whole device pixel.
        let start = Self::gradient(values, 0, (run_start + 2).min(len - 1), horizontal, color);
        let end = Self::gradient(
            values,
            run_end.saturating_sub(2),
            len - 1,
            horizontal,
            color,
        );
        let bytes = (start.stops.len() + end.stops.len()) * size_of::<peniko::ColorStop>();
        Self {
            start,
            end,
            split: mid as f64 + 0.5,
            bytes,
        }
    }

    /// The two gradients in the order a placement scaling the profile by
    /// `scale` draws them: a mirroring placement swaps them.
    fn in_device_order(&self, scale: f64) -> (&peniko::Gradient, &peniko::Gradient) {
        if scale > 0.0 {
            (&self.start, &self.end)
        } else {
            (&self.end, &self.start)
        }
    }

    /// A gradient through the samples `first..=last` of `values`, set at
    /// their pixel centers, where the bilinear filter returns the pixel
    /// itself. A sample inside a run of equal values adds nothing to the
    /// interpolation and is left out.
    fn gradient(
        values: &[u8],
        first: usize,
        last: usize,
        horizontal: bool,
        color: [u8; 4],
    ) -> peniko::Gradient {
        let span = (last + 1 - first) as f32;
        let stops: Vec<peniko::ColorStop> = (first..=last)
            .filter(|i| {
                *i == first
                    || *i == last
                    || values[*i] != values[*i - 1]
                    || values[*i] != values[*i + 1]
            })
            .map(|i| peniko::ColorStop {
                offset: ((i - first) as f32 + 0.5) / span,
                color: peniko::color::DynamicColor::from_alpha_color(Color::from_rgba8(
                    color[0], color[1], color[2], values[i],
                )),
            })
            .collect();
        let (from, to) = (first as f64, (last + 1) as f64);
        let (start, end) = if horizontal {
            ((from, 0.0), (to, 0.0))
        } else {
            ((0.0, from), (0.0, to))
        };
        peniko::Gradient::new_linear(start, end).with_stops(stops.as_slice())
    }
}

impl ShadowSlices {
    /// The bands of `pixels`, a `width` x `height` shadow image in `color`,
    /// or `None` when either band is empty.
    fn new(pixels: &[u8], width: u32, height: u32, color: [u8; 4]) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        let alpha = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
        let row_equal = |a: usize, b: usize| (0..w).all(|x| alpha(x, a) == alpha(x, b));
        let column_equal = |a: usize, b: usize| (0..h).all(|y| alpha(a, y) == alpha(b, y));
        let (mid_y, mid_x) = (h / 2, w / 2);
        let top = (0..mid_y).rev().take_while(|y| row_equal(*y, mid_y)).last();
        let bottom = (mid_y + 1..h).take_while(|y| row_equal(*y, mid_y)).last();
        let left = (0..mid_x)
            .rev()
            .take_while(|x| column_equal(*x, mid_x))
            .last();
        let right = (mid_x + 1..w)
            .take_while(|x| column_equal(*x, mid_x))
            .last();
        let (Some(top), Some(bottom), Some(left), Some(right)) = (top, bottom, left, right) else {
            return None;
        };
        let row: Vec<u8> = (0..w).map(|x| alpha(x, mid_y)).collect();
        let column: Vec<u8> = (0..h).map(|y| alpha(mid_x, y)).collect();
        Some(Self {
            top: top as u32,
            bottom: bottom as u32,
            left: left as u32,
            right: right as u32,
            row: ProfileHalves::new(&row, true, color),
            column: ProfileHalves::new(&column, false, color),
        })
    }

    /// Bytes the slices' gradients take.
    fn bytes(&self) -> usize {
        self.row.bytes + self.column.bytes
    }
}

thread_local! {
    static SHADOW_CACHE: RefCell<ShadowCache> = RefCell::default();
}

/// The image brush of a shadow of `shape` in `color`, or `None` when it is
/// too large to keep as an image.
fn shadow_brush(shape: ShadowShape, color: [u8; 4]) -> Option<CachedShadow> {
    let key = (shape.key(), color);
    if let Some(shadow) = SHADOW_CACHE.with_borrow(|cache| cache.images.get(&key).cloned()) {
        return Some(shadow);
    }
    let pixels = shadow_pixels(shape, color)?;
    let (width, height) = shape.image_size();
    let slices = ShadowSlices::new(&pixels, width, height, color).map(Arc::new);
    let bytes = pixels.len() + slices.as_ref().map_or(0, |slices| slices.bytes());
    let brush = peniko::ImageBrush::new(peniko::ImageData {
        data: peniko::Blob::new(Arc::new(pixels)),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::Alpha,
        width,
        height,
    });
    let shadow = CachedShadow { brush, slices };
    SHADOW_CACHE.with_borrow_mut(|cache| {
        // Dropping everything keeps the bound simple; an animation refills
        // the few shadows it draws on its next frame.
        if cache.bytes + bytes > CACHE_BYTES {
            cache.images.clear();
            cache.bytes = 0;
        }
        cache.bytes += bytes;
        cache.images.insert(key, shadow.clone());
    });
    Some(shadow)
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
    /// The wrapped scene, which records what is drawn into it while the
    /// page has a backdrop filter (see [`crate::backdrop_raster`]).
    scene: crate::backdrop_raster::Recording<'a, S>,
    /// The filtered layer whose content is being recorded.
    filtered: Option<FilteredLayer>,
    /// The filter work asked for so far, in pixels times weighted filter
    /// effects, the filtered layers inside other filtered layers included.
    filter_work: f64,
}

/// A layer pushed with a filter that this scene runs, and what is drawn into
/// it so far.
struct FilteredLayer {
    blend: BlendMode,
    alpha: f32,
    transform: Affine,
    clip: kurbo::BezPath,
    filter: Arc<Filter>,
    content: anyrender::Scene,
    /// The layers pushed in the content and not popped yet.
    depth: usize,
}

/// The most device pixels of one filtered layer's image. A larger layer is
/// passed on to the backend with its filter.
const MAX_FILTER_IMAGE_PIXELS: f64 = (1u64 << 24) as f64;

/// The most filter work one scene runs, in device pixels times weighted
/// filter effects (see [`effect_work`]). Past it the scene runs no more
/// filters and [`ShadowImageScene::check_filter_work`] reports the excess, so
/// that a short list of filter functions on many or large elements cannot
/// keep the renderer busy for minutes.
const MAX_FILTER_WORK: f64 = (1u64 << 30) as f64;

/// The filter work of drawing one recorded command again for a backdrop.
const REPLAY_WORK: f64 = 1024.0;

/// The passes over its image one filter effect makes: a blur runs three box
/// blurs along each axis, or a kernel of up to a dozen taps for a small
/// deviation, and a drop shadow blurs, moves and composites.
fn effect_work(effect: &anyrender::filters::FilterEffect) -> f64 {
    use anyrender::filters::FilterEffect;
    match effect {
        FilterEffect::GaussianBlur(_) => 6.0,
        FilterEffect::DropShadow(_) => 8.0,
        _ => 1.0,
    }
}

impl<'a, S: PaintScene> ShadowImageScene<'a, S> {
    /// Wrap `scene`, a scene that rasterizes what is drawn into it.
    pub fn new(scene: &'a mut S) -> Self {
        Self::with_filter_work(scene, 0.0)
    }

    /// `Err` with [`raikiri_traits::LimitKind::FilterWork`] when the filters
    /// drawn so far asked for more work than the scene runs: the layers past
    /// the limit were left out of the picture.
    pub fn check_filter_work(&self) -> Result<(), raikiri_traits::RenderError> {
        if self.filter_work > MAX_FILTER_WORK {
            return Err(raikiri_traits::RenderError::LimitExceeded {
                kind: raikiri_traits::LimitKind::FilterWork,
                limit: MAX_FILTER_WORK as u64,
                actual: self.filter_work as u64,
            });
        }
        Ok(())
    }

    /// Wrap `scene`, with `filter_work` of the scene's filter work spent.
    pub(crate) fn with_filter_work(scene: &'a mut S, filter_work: f64) -> Self {
        Self {
            scene: crate::backdrop_raster::Recording {
                scene,
                backdrops: None,
            },
            filtered: None,
            filter_work,
        }
    }

    /// The backdrop of a layer pushed through `transform` and clipped to
    /// `clip`, filtered by `filter`, as an image brush, the transform that
    /// places it and the rectangle it fills; `None` when nothing is drawn.
    /// `own_group` tells whether the layer last pushed is the group of the
    /// element itself, which is no part of its backdrop. The backdrop is
    /// rendered within the bounds of the clip and mirrored past them before
    /// it is filtered, so that a blur reads no color from outside it.
    fn backdrop_image(
        &mut self,
        transform: Affine,
        clip: &impl Shape,
        filter: &Filter,
        own_group: bool,
    ) -> Option<(peniko::ImageBrush, Affine, Rect)> {
        // A filter that moves no color runs in the device space, where the
        // backdrop is rendered as it was drawn, not resampled.
        let mut space = crate::filter_raster::filter_space(transform);
        let reach = crate::filter_raster::device_reach(filter, space).ceil();
        if reach == 0.0 {
            space = transform;
        }
        if transform.determinant() == 0.0 || space.determinant() == 0.0 {
            return None;
        }
        let to_space = space * transform.inverse();
        let area = space.transform_rect_bbox(clip.bounding_box()).expand();
        let padded = area.inflate(reach + 1.0, reach + 1.0);
        if area.width() < 1.0
            || area.height() < 1.0
            || padded.width() > f64::from(u16::MAX)
            || padded.height() > f64::from(u16::MAX)
            || padded.area() > MAX_FILTER_IMAGE_PIXELS
        {
            return None;
        }
        let passes: f64 = filter
            .nodes()
            .iter()
            .map(|node| effect_work(&node.effect))
            .sum();
        self.filter_work += padded.area() * passes;
        if self.filter_work > MAX_FILTER_WORK {
            return None;
        }
        let backdrop = self.scene.backdrops.as_ref()?.backdrop(own_group);
        // Each command drawn again counts as a block of pixels, so that many
        // small backdrops over a long page also meet the limit.
        self.filter_work += backdrop.commands.len() as f64 * REPLAY_WORK;
        if self.filter_work > MAX_FILTER_WORK {
            return None;
        }
        let (width, height) = (area.width() as u16, area.height() as u16);
        let mut painter = anyrender_vello_cpu::VelloCpuScenePainter {
            render_ctx: vello_cpu::RenderContext::new_with(
                width,
                height,
                vello_cpu::RenderSettings {
                    num_threads: 0,
                    ..vello_cpu::RenderSettings::default()
                },
            ),
            resources: vello_cpu::Resources::new(),
        };
        painter.append_scene(backdrop, Affine::translate((-area.x0, -area.y0)) * to_space);
        let pixmap = painter.finish();
        let image = crate::filter_raster::FilterImage::from_premultiplied(
            pixmap.data_as_u8_slice(),
            usize::from(width),
            usize::from(height),
        );
        // The image keeps a pixel of the mirrored backdrop on every side, so
        // that the edge of the clip reads no transparent pixel past the
        // image where the image is drawn rotated or scaled.
        let reach = reach as usize;
        let mut padded = crate::backdrop_raster::mirrored(&image, reach + 1);
        crate::filter_raster::apply_filter(&mut padded, filter, space);
        let image = crate::backdrop_raster::cropped(&padded, reach);
        let (width, height) = (image.width as u32, image.height as u32);
        let brush = peniko::ImageBrush::new(peniko::ImageData {
            data: peniko::Blob::new(Arc::new(image.to_premultiplied())),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
            width,
            height,
        });
        let place = transform * space.inverse() * Affine::translate((area.x0 - 1.0, area.y0 - 1.0));
        Some((
            brush,
            place,
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        ))
    }

    /// Render the content of `layer` to an image, run its filter over the
    /// image and draw the image.
    fn draw_filtered(&mut self, layer: FilteredLayer) {
        let FilteredLayer {
            blend,
            alpha,
            transform,
            clip,
            filter,
            content,
            ..
        } = layer;
        // The image is made in the space the filter runs in, which what was
        // drawn reaches through `to_space`, and drawn through `from_space`.
        let space = crate::filter_raster::filter_space(transform);
        if transform.determinant() == 0.0 || space.determinant() == 0.0 {
            return;
        }
        let to_space = space * transform.inverse();
        let area = crate::filter_raster::device_area(
            clip.bounding_box(),
            space,
            &filter,
            to_space.transform_rect_bbox(crate::filter_raster::drawn_bounds(&content)),
        );
        if area.width() < 1.0 || area.height() < 1.0 {
            return;
        }
        let too_large = area.width() > f64::from(u16::MAX)
            || area.height() > f64::from(u16::MAX)
            || area.area() > MAX_FILTER_IMAGE_PIXELS;
        // The backend runs the filter of a larger layer only within its
        // canvas, which holds no more pixels than the largest image here.
        let passes: f64 = filter
            .nodes()
            .iter()
            .map(|node| effect_work(&node.effect))
            .sum();
        self.filter_work += area.area().min(MAX_FILTER_IMAGE_PIXELS) * passes;
        if self.filter_work > MAX_FILTER_WORK {
            // The picture is rejected: the layer is left out.
            return;
        }
        if too_large {
            // Too large an image: the backend gets the layer with its filter.
            self.scene
                .push_layer(blend, alpha, transform, &clip, Some(filter), None);
            PaintScene::append_scene(self, content, Affine::IDENTITY);
            self.scene.pop_layer();
            return;
        }
        let (width, height) = (area.width() as u16, area.height() as u16);
        let mut painter = anyrender_vello_cpu::VelloCpuScenePainter {
            render_ctx: vello_cpu::RenderContext::new_with(
                width,
                height,
                vello_cpu::RenderSettings {
                    num_threads: 0,
                    ..vello_cpu::RenderSettings::default()
                },
            ),
            resources: vello_cpu::Resources::new(),
        };
        // Filtered layers and shadows inside the content are drawn as here,
        // and their filters count toward the work of this scene.
        let mut inner = ShadowImageScene::with_filter_work(&mut painter, self.filter_work);
        if self.scene.backdrops.is_some() {
            inner.scene.backdrops = Some(crate::backdrop_raster::Backdrops::default());
        }
        inner.append_scene(content, Affine::translate((-area.x0, -area.y0)) * to_space);
        self.filter_work = inner.filter_work;
        let pixmap = painter.finish();
        let mut image = crate::filter_raster::FilterImage::from_premultiplied(
            pixmap.data_as_u8_slice(),
            usize::from(width),
            usize::from(height),
        );
        crate::filter_raster::apply_filter(&mut image, &filter, space);
        let brush = peniko::ImageBrush::new(peniko::ImageData {
            data: peniko::Blob::new(Arc::new(image.to_premultiplied())),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
            width: u32::from(width),
            height: u32::from(height),
        });
        self.scene
            .push_layer(blend, alpha, transform, &clip, None, None);
        self.scene.fill(
            Fill::NonZero,
            transform * space.inverse() * Affine::translate((area.x0, area.y0)),
            brush.as_ref(),
            None,
            &Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        );
        self.scene.pop_layer();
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
        let Some(shadow) = shadow_brush(shape, color.to_rgba8().to_u8_array()) else {
            return false;
        };
        let margin = shape.margin();
        let (width, height) = shape.image_size();
        let place = transform
            * Affine::translate((rect.x0, rect.y0))
            * Affine::scale(resolution.recip())
            * Affine::translate((-margin, -margin));
        let image = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        if let Some(slices) = &shadow.slices
            && self.draw_sliced(place, image, &shadow.brush, slices)
        {
            return true;
        }
        self.scene
            .fill(Fill::NonZero, place, shadow.brush.as_ref(), None, &image);
        true
    }

    /// Draw a shadow image placed by `place` in nine pieces: the four corners
    /// from the image, the bands between them from gradients. Returns `false`
    /// when `place` rotates or skews the image, or the bands cover no whole
    /// device pixel.
    ///
    /// The pieces meet on whole device pixels, so no pixel is covered by two
    /// pieces' antialiased edges.
    fn draw_sliced(
        &mut self,
        place: Affine,
        image: Rect,
        brush: &peniko::ImageBrush,
        slices: &ShadowSlices,
    ) -> bool {
        let [a, b, c, d, e, f] = place.as_coeffs();
        if b != 0.0 || c != 0.0 {
            return false;
        }
        // Device spans of the image and of its bands. A band holds where the
        // bilinear filter reads only its rows (or columns): between the
        // pixel centers of its first and last.
        let span = |scale: f64, offset: f64, from: f64, to: f64| {
            let (p, q) = (scale * from + offset, scale * to + offset);
            (p.min(q), p.max(q))
        };
        let (x0, x1) = span(a, e, image.x0, image.x1);
        let (y0, y1) = span(d, f, image.y0, image.y1);
        let (band_x0, band_x1) = span(
            a,
            e,
            f64::from(slices.left) + 0.5,
            f64::from(slices.right) + 0.5,
        );
        let (band_y0, band_y1) = span(
            d,
            f,
            f64::from(slices.top) + 0.5,
            f64::from(slices.bottom) + 0.5,
        );
        let (band_x0, band_x1) = (band_x0.ceil(), band_x1.floor());
        let (band_y0, band_y1) = (band_y0.ceil(), band_y1.floor());
        if !(band_x0 < band_x1 && band_y0 < band_y1) {
            return false;
        }
        // Where the row's two gradients meet, on a whole device pixel. The
        // middle band keeps the column's halves apart.
        let split_x = (a * slices.row.split + e).round();
        let (row_low, row_high) = slices.row.in_device_order(a);
        let (column_low, column_high) = slices.column.in_device_order(d);
        let mut piece = |paint: PaintRef<'_>, area: &kurbo::BezPath| {
            self.scene
                .fill(Fill::NonZero, Affine::IDENTITY, paint, Some(place), area);
        };
        // Every row of the middle band repeats the row profile, and every
        // column between the corners above and below it repeats the column
        // profile.
        piece(
            row_low.into(),
            &Rect::new(x0, band_y0, split_x, band_y1).to_path(0.1),
        );
        piece(
            row_high.into(),
            &Rect::new(split_x, band_y0, x1, band_y1).to_path(0.1),
        );
        piece(
            column_low.into(),
            &Rect::new(band_x0, y0, band_x1, band_y0).to_path(0.1),
        );
        piece(
            column_high.into(),
            &Rect::new(band_x0, band_y1, band_x1, y1).to_path(0.1),
        );
        // The four corners in one image fill: a raster backend converts the
        // whole image for each fill that draws it.
        let mut corners = kurbo::BezPath::new();
        for area in [
            Rect::new(x0, y0, band_x0, band_y0),
            Rect::new(band_x1, y0, x1, band_y0),
            Rect::new(x0, band_y1, band_x0, y1),
            Rect::new(band_x1, band_y1, x1, y1),
        ] {
            corners.extend(area.path_elements(0.1));
        }
        piece(brush.as_ref().into(), &corners);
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
        self.filtered = None;
        self.filter_work = 0.0;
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
        // Filter Effects 2 §3: the backdrop, filtered, is drawn first in the
        // layer, within its clip. Pushed first in a filtered layer, the layer
        // is the element's own and its backdrop lies outside.
        if let Some(backdrop) = &backdrop_filter
            && self.scene.backdrops.is_some()
            && crate::filter_raster::runs_filter(backdrop)
        {
            let own_group = match &self.filtered {
                None => Some(true),
                Some(layer) if layer.depth == 0 && layer.content.commands.is_empty() => Some(false),
                Some(_) => None,
            };
            if let Some(own_group) = own_group {
                let image = self.backdrop_image(transform, clip, backdrop, own_group);
                self.push_layer(blend, alpha, transform, clip, filter, None);
                if let Some((brush, place, rect)) = image {
                    self.fill(Fill::NonZero, place, brush.as_ref(), None, &rect);
                }
                return;
            }
        }
        if let Some(layer) = &mut self.filtered {
            layer.depth += 1;
            layer
                .content
                .push_layer(blend, alpha, transform, clip, filter, backdrop_filter);
            return;
        }
        if let Some(filter) = &filter
            && backdrop_filter.is_none()
            && crate::filter_raster::runs_filter(filter)
        {
            self.filtered = Some(FilteredLayer {
                blend: blend.into(),
                alpha,
                transform,
                clip: clip.to_path(0.1),
                filter: filter.clone(),
                content: anyrender::Scene::new(),
                depth: 0,
            });
            return;
        }
        self.scene
            .push_layer(blend, alpha, transform, clip, filter, backdrop_filter);
    }
    fn push_clip_layer(&mut self, transform: Affine, clip: &impl Shape) {
        if let Some(layer) = &mut self.filtered {
            layer.depth += 1;
            layer.content.push_clip_layer(transform, clip);
            return;
        }
        self.scene.push_clip_layer(transform, clip);
    }
    fn pop_layer(&mut self) {
        match self.filtered.take() {
            Some(mut layer) if layer.depth > 0 => {
                layer.depth -= 1;
                layer.content.pop_layer();
                self.filtered = Some(layer);
            }
            Some(layer) => self.draw_filtered(layer),
            None => self.scene.pop_layer(),
        }
    }
    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
    ) {
        if let Some(layer) = &mut self.filtered {
            layer
                .content
                .stroke(style, transform, brush, brush_transform, shape);
            return;
        }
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
        if let Some(layer) = &mut self.filtered {
            layer
                .content
                .fill(style, transform, brush, brush_transform, shape);
            return;
        }
        let brush = brush.into();
        match crate::backdrop_raster::marker(&brush, shape) {
            Some(crate::backdrop_raster::Mark::Record) => {
                self.scene.backdrops.get_or_insert_with(Default::default);
                return;
            }
            Some(crate::backdrop_raster::Mark::Root) => {
                if let Some(backdrops) = &mut self.scene.backdrops {
                    backdrops.mark_root();
                }
                return;
            }
            None => {}
        }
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
        if let Some(layer) = &mut self.filtered {
            layer.content.draw_glyphs(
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
            return;
        }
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
        if let Some(layer) = &mut self.filtered {
            layer
                .content
                .draw_box_shadow(transform, rect, brush, radius, std_dev);
            return;
        }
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
