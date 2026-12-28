//! The groups, clips and layers that enclose the paint of an element and its
//! subtree.

use super::child_frames::{ChildFrames, ChildPlan};
use super::compositing;
use super::element_box::ElementBox;
use super::frames::{DeferralLayer, LayerClose, PaintFrame};
use super::paint_walk::{ClipScope, PaintWalk, TextClipMasks};
use super::{paint_generated_pseudo_in, push_overflow_clip};
use anyrender::PaintScene;
use kurbo::{Affine, Rect};
use peniko::{BlendMode, Compose, Mix};
use raikiri_style::property::{CssColor, MaskBox, MaskComposite, MaskImage, MaskMode, VisualBox};
use raikiri_style::resolve::ComputedBorderRadius;
use raikiri_style::{ComputedBackgroundLayer, ComputedLength, ComputedMaskLayer};
use raikiri_traits::{PaintInsets, PaintRect};
use std::sync::Arc;

impl<'w, S: PaintScene> PaintWalk<'w, S> {
    /// Open the group of `element` when it is translucent, clipped by
    /// `clip-path`, masked by `mask-image`, blended by `mix-blend-mode` or
    /// isolated, and push the frames that mask and close it after the
    /// complete subtree.
    pub(super) fn open_opacity_group(&mut self, element: &ElementBox<'w>) {
        let (cv, node_id) = (element.cv, element.node_id);
        // CSS Color 4 §3.3: opacity applies to the complete
        // element group, including its background, border, text,
        // generated content, and descendants. Keep this layer open
        // until the deferred `PaintAfter` and overflow clip frames
        // have finished so overlapping descendants are composited as
        // one group instead of being alpha-blended individually. The
        // clip path, the blend mode and isolation apply to the same group
        // (CSS Masking 1 §5.1, CSS Compositing and Blending 1 §3).
        let opacity = raikiri_dom::paint_rules::element_opacity_layer(self.document, node_id, cv);
        let compositing =
            raikiri_dom::paint_rules::element_compositing_group(self.document, node_id, cv);
        // Filter Effects 2 §3.1: a backdrop root bounds the backdrop of the
        // elements it contains, so it paints as a group of its own, which a
        // `will-change` alone forms too.
        let backdrop_root = self.backdrops
            && raikiri_dom::paint_rules::establishes_backdrop_root(self.document, node_id, cv);
        if opacity.is_none()
            && !compositing
            && !backdrop_root
            && !self.blend_isolators.contains(&node_id)
        {
            return;
        }
        let page = self.page_rect();
        let clip = compositing.then(|| self.clip_path_shape(element)).flatten();
        let blend = if compositing {
            BlendMode::new(compositing::blend_mix(cv.mix_blend_mode), Compose::SrcOver)
        } else {
            BlendMode::default()
        };
        let alpha = opacity.unwrap_or(1.0);
        // Filter Effects 1 §4: the filter applies first, then the clip, the
        // mask and the opacity of the group, which is what a layer does with
        // a filter, a clip and an opacity. A mask is composed over what the
        // group painted, so with a mask the filter runs in a layer of its own
        // inside the group.
        let filter = compositing
            .then(|| self.css_filter(element, &cv.filter))
            .flatten();
        let mask = compositing.then(|| self.mask_scene(element)).flatten();
        let (filter, inner_filter) = match mask {
            Some(_) => (None, filter),
            None => (filter, None),
        };
        match &clip {
            // The shape lies in the space of the element's box, inside the
            // transforms of the element and its ancestors.
            Some((path, rule)) => {
                // The CPU renderer clips a layer with the fill rule of the
                // last fill, which an empty fill sets.
                self.scene.fill(
                    *rule,
                    Affine::IDENTITY,
                    peniko::Color::TRANSPARENT,
                    None,
                    &Rect::ZERO,
                );
                self.scene
                    .push_layer(blend, alpha, Affine::IDENTITY, path, filter, None);
            }
            // A filter works in the space of the element, which the
            // transforms of the element and its ancestors map to the page.
            None if filter.is_some() && self.scene.transform.determinant() != 0.0 => {
                let area = self.scene.transform.inverse().transform_rect_bbox(page);
                self.scene
                    .push_layer(blend, alpha, Affine::IDENTITY, &area, filter, None);
            }
            None => self
                .scene
                .scene
                .push_layer(blend, alpha, Affine::IDENTITY, &page, None, None),
        }
        // This frame is pushed first so it closes after the
        // optional overflow clip and generated `::after` paint.
        self.stack.push(PaintFrame::PopOpacity);
        self.open_opacities += 1;
        // CSS Masking 1 §7: the mask applies to the group inside its clip
        // and before its opacity, so it closes just before the group.
        if let Some(mask) = mask {
            let transform = self.scene.transform;
            self.stack.push(PaintFrame::ApplyMask { mask, transform });
        }
        if let Some(t) = self.trace.as_deref_mut() {
            t.push(crate::PaintTraceEvent::PushOpacity(node_id, alpha));
        }
        if inner_filter.is_some() && self.scene.transform.determinant() != 0.0 {
            let area = self.scene.transform.inverse().transform_rect_bbox(page);
            self.scene.push_layer(
                BlendMode::default(),
                1.0,
                Affine::IDENTITY,
                &area,
                inner_filter,
                None,
            );
            self.stack.push(PaintFrame::PopOpacity);
            self.open_opacities += 1;
            if let Some(t) = self.trace.as_deref_mut() {
                t.push(crate::PaintTraceEvent::PushOpacity(node_id, 1.0));
            }
        }
        // The backdrop is the first content of the element, so it is drawn
        // inside the layer of the filter that a mask moves inward, which
        // then filters it with the rest of the element.
        if compositing {
            self.draw_backdrop_filter(element);
        }
        if backdrop_root {
            crate::backdrop_raster::mark(&mut *self.scene, crate::backdrop_raster::Mark::Root);
        }
    }

    /// The mask layers of `element` composed into one mask, in the space of
    /// the element, or `None` when it has no mask image or none can be drawn
    /// here.
    ///
    /// Each layer is painted as a background layer is, with its position,
    /// size and repetition, placed in its `mask-origin` box and clipped to its
    /// `mask-clip` box without the corner curve (CSS Masking 1 §7). The layers
    /// are composed bottom first, each over the result of the layers below it
    /// by its `mask-composite` operator (§7.8); the bottom layer has nothing to
    /// compose with. A layer is used by its alpha, or with `mask-mode:
    /// luminance` by the luminance of its colors (§7.2). A layer whose image
    /// does not load, or an empty border box, masks the element away (§7.1:
    /// such a reference is a transparent black layer). A layer whose image is
    /// `none` takes no part. A reference to a `<mask>` element of the
    /// document, and an image without any image source to load it from, are
    /// left out; with no layer left the element is unmasked.
    fn mask_scene(&mut self, element: &ElementBox<'w>) -> Option<Arc<anyrender::Scene>> {
        let pixel_source = self.pixel_source.is_some();
        // A `none` layer is a transparent layer that still composes with the
        // layers below it (CSS Masking 1 §7.1). This painter cannot draw a
        // `<mask>` element of the document, nor a picture without an image
        // source to load it from, so it leaves those layers out, and the
        // element unmasked when no other image is left.
        let layers: Vec<&ComputedMaskLayer> =
            super::painted_layers(element.cv.mask_layers(), "mask", self.warnings)
                .iter()
                .filter(|layer| {
                    layer
                        .image
                        .url()
                        .is_none_or(|url| !url.starts_with('#') && pixel_source)
                })
                .collect();
        if layers.iter().all(|layer| layer.image == MaskImage::None) {
            return None;
        }
        let area = Rect::new(
            f64::from(element.paint_x),
            f64::from(element.paint_y),
            f64::from(element.paint_x + element.layout.size.width),
            f64::from(element.paint_y + element.paint_background_height),
        );
        let mut mask = anyrender::Scene::new();
        for (index, layer) in layers.iter().rev().enumerate() {
            let content = self.mask_layer_scene(element, layer);
            let compose = match layer.composite {
                _ if index == 0 => Compose::SrcOver,
                MaskComposite::Subtract => Compose::SrcOut,
                MaskComposite::Intersect => Compose::SrcIn,
                MaskComposite::Exclude => Compose::Xor,
                _ => Compose::SrcOver,
            };
            let filter = (layer.mode == MaskMode::Luminance).then(luminance_to_alpha);
            mask.push_layer(
                BlendMode::new(Mix::Normal, compose),
                1.0,
                Affine::IDENTITY,
                &area,
                filter,
                None,
            );
            if layer.mode == MaskMode::Luminance {
                // Color matrices read unpremultiplied RGB. Over opaque black
                // the input is alpha * RGB, so the matrix produces alpha
                // times luminance (CSS Masking 1 §7.2).
                mask.fill(
                    peniko::Fill::NonZero,
                    Affine::IDENTITY,
                    peniko::Color::BLACK,
                    None,
                    &area,
                );
            }
            mask.append_scene(content, Affine::IDENTITY);
            mask.pop_layer();
        }
        Some(Arc::new(mask))
    }

    /// One mask layer of `element` painted as a background layer.
    fn mask_layer_scene(
        &mut self,
        element: &ElementBox<'w>,
        mask: &ComputedMaskLayer,
    ) -> anyrender::Scene {
        let mut layer = ComputedBackgroundLayer::initial();
        layer.image = mask.image.clone();
        layer.position = mask.position;
        layer.size = mask.size.clone();
        layer.repeat = mask.repeat;
        layer.origin = layout_box(mask.origin);
        layer.clip = layout_box(mask.clip);
        let mut scene = anyrender::Scene::new();
        super::paint_element_background(
            self.image_cache,
            &mut scene,
            element.layout.size.width,
            // The painted height, which holds generated content that layout
            // left out, as the background of the box does.
            element.paint_background_height,
            element.paint_x,
            element.paint_y,
            CssColor::TRANSPARENT,
            std::slice::from_ref(&layer),
            element.cv.color,
            &ComputedBorderRadius::all(ComputedLength(0.0)),
            &element.painted_border,
            &element.layout.padding,
            self.background_env(element),
            self.pixel_source,
            &mut *self.warnings,
        );
        scene
    }

    /// Keep what the open group painted where `mask`, drawn through
    /// `transform`, is opaque.
    pub(super) fn apply_mask(&mut self, mask: Arc<anyrender::Scene>, transform: Affine) {
        let page = self.page_rect();
        self.scene.scene.push_layer(
            BlendMode::new(Mix::Normal, Compose::DestIn),
            1.0,
            Affine::IDENTITY,
            &page,
            None,
            None,
        );
        self.scene
            .scene
            .append_scene(Arc::unwrap_or_clone(mask), transform);
        self.scene.scene.pop_layer();
    }

    /// The page area in the coordinates of the scene under the transforms.
    fn page_rect(&self) -> Rect {
        Rect::new(
            0.0,
            0.0,
            f64::from(self.page_box.width.max(0.0)),
            f64::from(self.page_box.height.max(0.0)),
        )
    }

    /// Whether `element` paints `background-clip: text` layers, which are
    /// cut to the glyphs of what it paints (CSS Backgrounds 4 §2.6).
    pub(super) fn clips_background_to_text(&self, element: &ElementBox<'w>) -> bool {
        element.paints_on_page
            && self.canvas_owner != Some(element.node_id)
            && super::has_text_clip(element.cv)
            && !raikiri_dom::paint_rules::hides_empty_table_cell(
                self.document,
                self.cascade,
                element.node_id,
            )
    }

    /// Whether this walk paints text shadows: not when it records the glyph
    /// masks of `background-clip: text`, which are the text alone. That walk
    /// only records the masks and its paint is discarded, so no shadow on
    /// the page is lost.
    pub(super) fn paints_text_shadows(&self) -> bool {
        !matches!(self.text_clip_masks, TextClipMasks::Record(_))
    }

    /// Whether this walk records the glyph masks of the boxes with
    /// `background-clip: text`, and so records what `element` paints.
    pub(super) fn records_text_clip_mask(&self, element: &ElementBox<'w>) -> bool {
        matches!(self.text_clip_masks, TextClipMasks::Record(_))
            && self.clips_background_to_text(element)
    }

    /// Start recording what `element` paints, when this walk records the
    /// glyph masks and it has `background-clip: text` layers. The frame that
    /// ends the recording is pushed with the clips of the element (see
    /// [`Self::open_clips`]).
    pub(super) fn begin_text_clip(&mut self, element: &ElementBox<'w>) {
        if self.records_text_clip_mask(element) {
            self.text_clip_nodes.push(element.node_id);
            self.scene.scene.begin_capture();
        }
    }

    /// Keep the glyphs of what the innermost recorded element painted as its
    /// mask, and paint it.
    pub(super) fn end_text_clip(&mut self) {
        let content = self.scene.scene.end_capture();
        let node_id = self.text_clip_nodes.pop().unwrap_or_default();
        if let TextClipMasks::Record(masks) = &mut self.text_clip_masks {
            masks
                .entry(node_id)
                .or_default()
                .append_scene(compositing::glyph_mask(&content), Affine::IDENTITY);
        }
        self.scene.scene.append_scene(content, Affine::IDENTITY);
    }

    /// Paint the `background-clip: text` layers that `paint` paints of
    /// `node_id` where the glyphs of its mask are.
    pub(super) fn paint_text_clipped(&mut self, node_id: usize, paint: impl FnOnce(&mut Self)) {
        let page = self.page_rect();
        self.scene.scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &page,
            None,
            None,
        );
        paint(self);
        #[rustfmt::skip]
        let mask = if let TextClipMasks::Apply(masks) = &self.text_clip_masks { masks.get(&node_id).cloned() } else { None };
        let mask = mask.unwrap_or_default();
        let scene = &mut self.scene.scene;
        scene.push_layer(
            BlendMode::new(Mix::Normal, Compose::DestIn),
            1.0,
            Affine::IDENTITY,
            &page,
            None,
            None,
        );
        scene.append_scene(mask, Affine::IDENTITY);
        scene.pop_layer();
        scene.pop_layer();
    }

    /// Draw the backdrop of `element` through its `backdrop-filter`, first in
    /// its group and within its border box with the corners rounded (Filter
    /// Effects 2 §3), as an empty layer whose backdrop filter a raster scene
    /// runs.
    fn draw_backdrop_filter(&mut self, element: &ElementBox<'w>) {
        // Filter Effects 2 §3: the root element has no backdrop.
        if element.node_id == self.root_id {
            return;
        }
        let Some(filter) = self.css_filter(element, &element.cv.backdrop_filter) else {
            return;
        };
        let (x, y) = (f64::from(element.paint_x), f64::from(element.paint_y));
        // The painted part of the box, as its background paints it on this
        // page or column.
        let width = f64::from(element.layout.size.width);
        let height = f64::from(element.paint_background_height);
        let radii = super::used_border_radii(&element.paint_border_radius, width, height);
        let clip = super::rounded_rect_path(x, y, x + width, y + height, radii);
        self.scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &clip,
            None,
            Some(filter),
        );
        self.scene.pop_layer();
    }

    /// The filter `functions` of `element` as the filter of a layer.
    fn css_filter(
        &self,
        element: &ElementBox<'w>,
        functions: &[raikiri_style::property::FilterFunction],
    ) -> Option<std::sync::Arc<anyrender::Filter>> {
        let root = self
            .cascade
            .computed
            .get(self.root_id)
            .unwrap_or(element.cv);
        let viewport = (self.page_box.width, self.page_box.height);
        compositing::css_filter(element.cv, functions, root, viewport)
    }

    /// The shape the `clip-path` of `element` clips its group to.
    fn clip_path_shape(&mut self, element: &ElementBox<'w>) -> Option<compositing::ClipShape> {
        let layout = element.layout;
        let boxes = compositing::ReferenceBoxes {
            border_box: Rect::new(
                f64::from(element.paint_x),
                f64::from(element.paint_y),
                f64::from(element.paint_x + layout.size.width),
                f64::from(element.paint_y + layout.size.height),
            ),
            border: layout.border,
            padding: layout.padding,
            margin: layout.margin,
            border_radius: element.paint_border_radius,
        };
        let root = self
            .cascade
            .computed
            .get(self.root_id)
            .unwrap_or(element.cv);
        let viewport = (self.page_box.width, self.page_box.height);
        let (document, outlines) = (self.document, &mut self.clip_outlines);
        let shape = compositing::clip_path_shape(
            element.cv,
            &boxes,
            root,
            viewport,
            |url, width, height| outlines.outline(document, url, width, height),
        );
        self.warnings.extend(self.clip_outlines.take_warning());
        shape
    }

    /// Push the frames that close the clips of `element` after its subtree,
    /// and open its overflow clip. Return that clip and the transform it was
    /// pushed in.
    pub(super) fn open_clips(
        &mut self,
        element: &ElementBox<'w>,
    ) -> Option<(raikiri_traits::PaintClip, Affine)> {
        let ElementBox {
            node_id,
            layout,
            paint_x,
            paint_y,
            paint_height,
            multicol_clip_pushed,
            fragmentainer_clip_pushed,
            ..
        } = *element;
        let (document, cascade, page_box) = (self.document, self.cascade, self.page_box);
        // The fragmentainer clip encloses the element and its children;
        // close it after any element-local overflow clip.
        if multicol_clip_pushed {
            self.stack.push(PaintFrame::PopClip);
            self.clip_scopes.push(ClipScope::Eager);
        }
        if fragmentainer_clip_pushed {
            self.stack.push(PaintFrame::PopClip);
            self.clip_scopes.push(ClipScope::Eager);
        }
        // Fragment clips opened before the capture stay outside it. The
        // element's overflow clip below belongs inside the capture instead.
        // The recording of what the element paints for its text-clipped
        // layers started before the capture of its negative stack levels,
        // inside the fragment clips.
        if self.records_text_clip_mask(element) {
            self.stack.push(PaintFrame::EndTextClip);
        }
        if self.negative_levels.holds(node_id) {
            self.stack.push(PaintFrame::EndNegativeContext(node_id));
        }
        // CSS Overflow 3 §3.1: non-visible overflow clips descendants to
        // the padding box. Min edges are floored outward so a fractional
        // padding-box origin does not antialias-cut pixel-snapped descendant
        // backgrounds (which round to integers); this mirrors the multicol
        // clip origin flooring. The clip is pushed only after painting the
        // element itself, then popped after its complete subtree via the
        // explicit stack frame.
        let mut overflow_clip_pushed = None;
        if let Some(resolved) = raikiri_dom::paint_rules::overflow_clip(
            document,
            cascade,
            node_id,
            PaintRect::new(paint_x, paint_y, layout.size.width, paint_height),
            PaintInsets::new(
                layout.border.top,
                layout.border.right,
                layout.border.bottom,
                layout.border.left,
            ),
        ) {
            self.begin_clip_scope(!element.paints_on_page);
            let transform = self.scene.transform;
            // A `border-shape` clips the overflow to its inner shape, as
            // border radii do (CSS Borders 4 §6.5.3).
            let shape = (resolved.clip_x && resolved.clip_y)
                .then(|| {
                    self.border_shape_paths(
                        element,
                        (paint_x, paint_y, layout.size.width, paint_height),
                    )
                })
                .flatten()
                .map(|paths| paths.content);
            let clip = match &shape {
                Some(shape) => {
                    super::border_shape::push_overflow_shape(self.scene, shape, resolved)
                }
                None => push_overflow_clip(self.scene, resolved, &page_box),
            };
            match shape {
                Some(shape) => {
                    self.overflow_shapes.insert(node_id, shape);
                }
                None => {
                    self.overflow_shapes.remove(&node_id);
                }
            }
            self.stack.push(PaintFrame::PopClip);
            self.opened_overflow_clip(node_id, resolved, transform);
            overflow_clip_pushed = Some((resolved, transform));
            if let Some(t) = self.trace.as_deref_mut() {
                let event = crate::PaintTraceEvent::PushOverflowClip(
                    node_id,
                    [clip.x0, clip.y0, clip.x1, clip.y1],
                );
                t.push(event.clone());
                self.trace_clips.push(event);
            }
        }
        overflow_clip_pushed
    }

    /// Paint the `::before` content of `element` again, inside its overflow
    /// clip, when it has column rules, and return its advance.
    pub(super) fn paint_generated_overlay(
        &mut self,
        element: &ElementBox<'w>,
        has_column_rules: bool,
    ) -> Option<f32> {
        let ElementBox {
            node_id,
            layout,
            paint_height,
            paints_on_page,
            paints_as_absolute_continuation,
            generated_x,
            generated_y,
            ..
        } = *element;
        let (document, cascade, counter_snapshots) =
            (self.document, self.cascade, self.counter_snapshots);
        // A column rule is below all content, including a standalone
        // generated overlay that the inline engine did not lay out.
        if has_column_rules
            && paints_on_page
            && !paints_as_absolute_continuation
            && !raikiri_dom::paint_rules::hides_empty_table_cell(document, cascade, node_id)
        {
            Some(paint_generated_pseudo_in(
                &mut *self.scene,
                document,
                cascade,
                node_id,
                raikiri_style::PseudoElem::Before,
                generated_x,
                generated_y,
                layout.size.width,
                paint_height,
                counter_snapshots,
                element.decoration_clip,
            ))
        } else {
            None
        }
    }

    /// Push the frame that paints the `::after` content of `element` after
    /// its children, and say whether it was pushed.
    pub(super) fn push_after(&mut self, element: &ElementBox<'w>, before_advance: f32) -> bool {
        let ElementBox {
            node_id,
            layout,
            paint_height,
            paints_on_page,
            paints_as_absolute_continuation,
            generated_x,
            generated_y,
            generated_content_advance,
            ..
        } = *element;
        // Push this after the clip-pop frame and before children.
        // Children therefore paint first, then `::after`, then the
        // clip closes.  A full IFC would place the after run after
        // laid-out inline descendants; this minimal path uses the
        // generated-before advance as its only inline position.
        let after_pushed = paints_on_page && !paints_as_absolute_continuation;
        if after_pushed {
            self.stack.push(PaintFrame::PaintAfter {
                node_id,
                x: generated_x,
                y: generated_y,
                width: layout.size.width,
                height: paint_height,
                before_advance,
                content_advance: generated_content_advance,
                clip: element.decoration_clip,
            });
        }
        after_pushed
    }

    /// Open the layer of `element` when it has one, and put its frames on
    /// the stack, or in the layer when its inline content waits for the end.
    pub(super) fn place_frames(
        &mut self,
        element: &ElementBox<'w>,
        plan: &ChildPlan,
        frames: ChildFrames<'w>,
        lines_frame: Option<PaintFrame<'w>>,
    ) {
        let ElementBox {
            node,
            node_id,
            generates_box,
            ..
        } = *element;
        let ChildPlan {
            defers,
            hold_lines,
            negative_content,
            merge,
            after_pushed,
            ..
        } = *plan;
        let (document, cascade) = (self.document, self.cascade);
        let ChildFrames {
            children: child_frames,
            below_lines: below_lines_frames,
            blocks: mut block_frames,
        } = frames;
        let finish_lines = hold_lines.then_some(PaintFrame::FinishLines { root: node_id });
        // While the glyph masks are recorded, a box with `background-clip:
        // text` also keeps the positioned boxes of its subtree, whose glyphs
        // are part of its mask.
        let records_mask = self.records_text_clip_mask(element);
        let stack = &mut self.stack;
        let deferral_scopes = &mut self.deferral_scopes;
        // A `display: contents` element has no box, so its children
        // share the enclosing layer.
        if !defers && generates_box {
            let allowed = deferral_scopes.last().is_some_and(|layer| layer.allowed)
                && !node.is_multicol_container();
            let close = if self.negative_levels.holds(node_id) || records_mask {
                LayerClose::Paint
            } else {
                merge.unwrap_or(
                    if raikiri_dom::paint_rules::hoists_positioned_content(
                        document, cascade, node_id,
                    ) {
                        LayerClose::Hoist
                    } else {
                        LayerClose::Paint
                    },
                )
            };
            let mut layer = DeferralLayer::new(allowed, close);
            layer.after = after_pushed;
            deferral_scopes.push(layer);
            stack.push(PaintFrame::EndDeferral);
        }
        if (defers || merge.is_some()) && node.is_ifc_root() {
            if let Some(layer) = deferral_scopes.last_mut() {
                let pending = &mut layer.pending;
                pending.extend(below_lines_frames.into_iter().rev());
                if negative_content && !block_frames.is_empty() {
                    pending.push(PaintFrame::TraceBelowBlocks { root: node_id });
                    pending.extend(std::mem::take(&mut block_frames).into_iter().rev());
                }
                pending.extend(lines_frame);
                pending.extend(child_frames.into_iter().rev());
                pending.extend(finish_lines);
                // A standalone `::after` still follows the content
                // it is generated after.
                if defers && after_pushed {
                    pending.extend(stack.pop());
                }
            }
        } else {
            stack.extend(finish_lines);
            stack.extend(child_frames);
            stack.extend(lines_frame);
            if negative_content && !block_frames.is_empty() {
                stack.extend(std::mem::take(&mut block_frames));
                stack.push(PaintFrame::TraceBelowBlocks { root: node_id });
            }
            stack.extend(below_lines_frames);
        }
        stack.extend(block_frames);
    }
}

/// The box of an element with a CSS layout box that a mask `<coord-box>`
/// names (CSS Masking 1 §7.6): its content box for `fill-box`, its border box
/// for `stroke-box` and `view-box`. `no-clip` keeps the border box, past
/// which nothing of the element is painted under a mask here.
fn layout_box(mask_box: MaskBox) -> VisualBox {
    match mask_box {
        MaskBox::ContentBox | MaskBox::FillBox => VisualBox::ContentBox,
        MaskBox::PaddingBox => VisualBox::PaddingBox,
        _ => VisualBox::BorderBox,
    }
}

/// The filter that turns the luminance of a mask layer into its alpha
/// (CSS Masking 1 §7.2, with the luminance coefficients of §8.1).
fn luminance_to_alpha() -> Arc<anyrender::Filter> {
    #[rustfmt::skip]
    let matrix = anyrender::filters::color_transformation::ColorMatrix([
        0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0,
        0.2125, 0.7154, 0.0721, 0.0, 0.0,
    ]);
    Arc::new(anyrender::Filter::single(
        anyrender::filters::FilterEffect::ColorMatrix(matrix),
    ))
}
