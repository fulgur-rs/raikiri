//! Backdrop filters for raster scenes (Filter Effects 2 §3
//! <https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty>).
//!
//! The backdrop of an element is what was painted before it, up to its
//! nearest ancestor that is a backdrop root. A raster backend has no access
//! to what it painted, so [`crate::ShadowImageScene`] records the commands it
//! forwards while a page with a backdrop filter is drawn, and renders the
//! backdrop again from them. The painter tells the scene where to start and
//! which groups are backdrop roots with empty fills of marker colors, which
//! reach the scene in their place in paint order through any recording or
//! transforming scene in between.

use anyrender::{Glyph, NormalizedCoord, PaintRef, PaintScene, RenderContext, Scene};
use kurbo::{Affine, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use raikiri_style::CascadeResult;
use std::{any::Any, sync::Arc};

/// The marker that starts the recording of a page: the page draws a
/// backdrop filter.
const RECORD: Color = Color::from_rgba8(0x62, 0x64, 0x72, 0);
/// The marker that makes the layer last pushed a backdrop root.
const ROOT: Color = Color::from_rgba8(0x62, 0x64, 0x6f, 0);

/// What a fill is to a scene that runs backdrop filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Start recording what is drawn.
    Record,
    /// The layer last pushed is a backdrop root.
    Root,
}

/// Draw `mark` into `scene`: a fill that covers nothing, in a transparent
/// color, so that a scene that does not know the marker draws nothing.
pub(crate) fn mark(scene: &mut impl PaintScene, mark: Mark) {
    let color = match mark {
        Mark::Record => RECORD,
        Mark::Root => ROOT,
    };
    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &Rect::ZERO);
}

/// Start the recording of `scene` when an element of `cascade` has a
/// backdrop filter.
pub(crate) fn mark_page(scene: &mut impl PaintScene, cascade: &CascadeResult) {
    if cascade
        .computed
        .iter()
        .any(|cv| !cv.backdrop_filter.is_empty())
    {
        mark(scene, Mark::Record);
    }
}

/// The marker a fill of `brush` over `shape` is, if any.
pub(crate) fn marker(brush: &PaintRef<'_>, shape: &impl Shape) -> Option<Mark> {
    let PaintRef::Solid(color) = brush else {
        return None;
    };
    if shape.bounding_box() != Rect::ZERO {
        return None;
    }
    [(RECORD, Mark::Record), (ROOT, Mark::Root)]
        .into_iter()
        .find_map(|(marker, mark)| (*color == marker).then_some(mark))
}

/// What was drawn since the recording started, and the layers still open.
#[derive(Default)]
pub(crate) struct Backdrops {
    history: Scene,
    open: Vec<OpenLayer>,
}

/// A layer pushed and not popped yet.
struct OpenLayer {
    /// The index of the command that pushed it.
    start: usize,
    /// Whether its group is a backdrop root.
    root: bool,
}

impl Backdrops {
    /// Make the layer last pushed a backdrop root.
    pub(crate) fn mark_root(&mut self) {
        if let Some(layer) = self.open.last_mut() {
            layer.root = true;
        }
    }

    /// The backdrop of an element whose own group was the last layer pushed
    /// when `own_group` holds: what was drawn in its nearest backdrop root,
    /// with the layers opened since closed again.
    pub(crate) fn backdrop(&self, own_group: bool) -> Scene {
        let commands = &self.history.commands;
        let outer = match own_group {
            true => self.open.len().saturating_sub(1),
            false => self.open.len(),
        };
        let root = self.open[..outer].iter().rposition(|layer| layer.root);
        let from = root.map_or(0, |index| self.open[index].start + 1);
        let to = self
            .open
            .get(outer)
            .map_or(commands.len(), |layer| layer.start);
        let mut scene = Scene {
            tolerance: self.history.tolerance,
            commands: commands[from..to].to_vec(),
        };
        let still_open = outer - root.map_or(0, |index| index + 1);
        for _ in 0..still_open {
            scene.pop_layer();
        }
        scene
    }
}

/// A scene that forwards what is drawn into it, and records it while
/// [`Self::backdrops`] is set.
pub(crate) struct Recording<'a, S> {
    pub(crate) scene: &'a mut S,
    pub(crate) backdrops: Option<Backdrops>,
}

impl<S: RenderContext> RenderContext for Recording<'_, S> {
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

impl<S: PaintScene> PaintScene for Recording<'_, S> {
    fn reset(&mut self) {
        self.backdrops = None;
        self.scene.reset();
    }
    fn push_layer(
        &mut self,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<anyrender::Filter>>,
        backdrop_filter: Option<Arc<anyrender::Filter>>,
    ) {
        let blend = blend.into();
        if let Some(backdrops) = &mut self.backdrops {
            backdrops.open.push(OpenLayer {
                start: backdrops.history.commands.len(),
                root: false,
            });
            backdrops.history.push_layer(
                blend,
                alpha,
                transform,
                clip,
                filter.clone(),
                backdrop_filter.clone(),
            );
        }
        self.scene
            .push_layer(blend, alpha, transform, clip, filter, backdrop_filter);
    }
    fn push_clip_layer(&mut self, transform: Affine, clip: &impl Shape) {
        if let Some(backdrops) = &mut self.backdrops {
            backdrops.open.push(OpenLayer {
                start: backdrops.history.commands.len(),
                root: false,
            });
            backdrops.history.push_clip_layer(transform, clip);
        }
        self.scene.push_clip_layer(transform, clip);
    }
    fn pop_layer(&mut self) {
        if let Some(backdrops) = &mut self.backdrops {
            backdrops.open.pop();
            backdrops.history.pop_layer();
        }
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
        let brush = brush.into();
        if let Some(backdrops) = &mut self.backdrops {
            backdrops
                .history
                .stroke(style, transform, brush.clone(), brush_transform, shape);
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
        let brush = brush.into();
        if let Some(backdrops) = &mut self.backdrops {
            backdrops
                .history
                .fill(style, transform, brush.clone(), brush_transform, shape);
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
        let (style, brush) = (style.into(), brush.into());
        if let Some(backdrops) = &mut self.backdrops {
            backdrops.history.draw_glyphs(
                font,
                font_size,
                hint,
                normalized_coords,
                embolden,
                style,
                brush.clone(),
                brush_alpha,
                transform,
                glyph_transform,
                glyphs.clone(),
            );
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
        if let Some(backdrops) = &mut self.backdrops {
            backdrops
                .history
                .draw_box_shadow(transform, rect, brush, radius, std_dev);
        }
        self.scene
            .draw_box_shadow(transform, rect, brush, radius, std_dev);
    }
}

/// Extend `image`, `width` by `height` pixels, by `reach` pixels on every
/// side with its own pixels mirrored at its edges, so that a filter run over
/// the larger image reads no color from outside the backdrop.
pub(crate) fn mirrored(
    image: &crate::filter_raster::FilterImage,
    reach: usize,
) -> crate::filter_raster::FilterImage {
    let (width, height) = (image.width, image.height);
    let index = |i: usize, length: usize| {
        // The pixel `i - reach` of a line that repeats mirrored both ways.
        let period = 2 * length;
        let at = (i as isize - reach as isize).rem_euclid(period as isize) as usize;
        if at < length { at } else { period - 1 - at }
    };
    let (padded_width, padded_height) = (width + 2 * reach, height + 2 * reach);
    let mut pixels = Vec::with_capacity(padded_width * padded_height);
    for y in 0..padded_height {
        let row = index(y, height) * width;
        pixels.extend((0..padded_width).map(|x| image.pixels[row + index(x, width)]));
    }
    crate::filter_raster::FilterImage {
        width: padded_width,
        height: padded_height,
        pixels,
    }
}

/// The pixels of `image` past `reach` on every side: the inverse of
/// [`mirrored`] in size.
pub(crate) fn cropped(
    image: &crate::filter_raster::FilterImage,
    reach: usize,
) -> crate::filter_raster::FilterImage {
    let (width, height) = (image.width - 2 * reach, image.height - 2 * reach);
    let mut pixels = Vec::with_capacity(width * height);
    for y in reach..reach + height {
        let row = y * image.width;
        pixels.extend_from_slice(&image.pixels[row + reach..row + reach + width]);
    }
    crate::filter_raster::FilterImage {
        width,
        height,
        pixels,
    }
}

#[cfg(test)]
mod tests;
