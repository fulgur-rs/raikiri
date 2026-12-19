//! Paint-only affine context. Geometry, brushes, glyphs and clips share the
//! same matrix; layout coordinates and the backend contract stay unchanged.

use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, GlyphPixelSnap, MaskMode, NonUniformRoundedRect,
    NormalizedCoord, PaintRef, PaintScene, RenderContext, Scene,
};
use kurbo::{Affine, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use std::{any::Any, sync::Arc};

/// The matrix of a [`raikiri_traits::PaintTransform`].
pub(crate) fn affine(transform: raikiri_traits::PaintTransform) -> Affine {
    let raikiri_traits::PaintTransform {
        a, b, c, d, e, f, ..
    } = transform;
    Affine::new([a, b, c, d, e, f].map(f64::from))
}

/// Whether `transform` maps the plane onto itself, so that what is painted
/// through it is rendered (CSS Transforms 1 §6).
pub(crate) fn is_invertible(transform: Affine) -> bool {
    transform.is_finite() && transform.determinant() != 0.0
}

pub(crate) struct TransformScene<'a, S> {
    pub scene: &'a mut S,
    pub transform: Affine,
}

impl<S: RenderContext> RenderContext for TransformScene<'_, S> {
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

impl<S: PaintScene> PaintScene for TransformScene<'_, S> {
    fn append_scene(&mut self, scene: Scene, scene_transform: Affine) {
        // Preserve owned stop buffers across capture composition. The trait
        // default replays fills and clones their gradients in recording scenes.
        self.scene
            .append_scene(scene, self.transform * scene_transform);
    }

    fn reset(&mut self) {
        self.scene.reset();
    }
    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        self.scene.push_layer(
            fill,
            blend,
            alpha,
            self.transform * transform,
            clip,
            filter,
            backdrop_filter,
        );
    }
    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        self.scene
            .push_clip_layer(fill, self.transform * transform, clip);
    }
    fn push_mask_layer(
        &mut self,
        fill: Fill,
        mode: MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.scene
            .push_mask_layer(fill, mode, self.transform * transform, clip);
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
        anti_aliasing: AntiAliasing,
    ) {
        self.scene.stroke(
            style,
            self.transform * transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        );
    }
    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        self.scene.fill(
            style,
            self.transform * transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        );
    }
    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        self.scene.draw_glyphs(
            font,
            font_size,
            pixel_snap,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            self.transform * transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        );
    }
    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        self.scene.draw_box_shadow(
            self.transform * transform,
            box_shape,
            offset,
            spread,
            std_dev,
            color,
            kind,
        );
    }
}

#[cfg(test)]
mod tests;
