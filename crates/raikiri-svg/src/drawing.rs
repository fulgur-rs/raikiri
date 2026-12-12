//! The cost of drawing a tree, checked before resvg draws it.
//!
//! resvg fills every shape over the pixels its bounds cover, gives every
//! group that has opacity, a clip path, a mask, a blend mode or filters a
//! layer of its own, which it lets grow to five canvases on each side, and
//! draws the tile of a pattern again for every shape painted with it. The
//! output byte limit bounds none of that, so a small document could ask for
//! hours of filling, for gigabytes of layers held at once, or for a walk that
//! grows with the power of a chain of patterns. The check follows the tree the
//! way resvg draws it, charges each shape the pixels it can touch and each
//! layer and tile the pixels it holds, and fails the picture over a budget
//! instead of starting. Every node it visits costs something, so the check
//! itself stops after a bounded number of steps.

use crate::{DEFAULT_MAX_OUTPUT_BYTES, SvgDrawBudget, SvgError};
use usvg::{Node, Paint};

/// Most work drawing one picture may do, in pixel operations. Filling a pixel
/// once is one operation.
const MAX_DRAW_WORK: u64 = 1 << 32;
/// Most bytes the layers, clip and mask buffers, and pattern tiles that are
/// alive at once may hold: 32 output-sized buffers, enough for the largest
/// layer resvg makes for the largest canvas, with room to spare.
const MAX_HELD_BYTES: u64 = 32 * DEFAULT_MAX_OUTPUT_BYTES;
/// What visiting a node costs, whatever it draws: resvg sets up every shape
/// and every group it meets.
const NODE_WORK: f64 = 1024.0;
/// What each segment of a path costs: resvg builds an edge for it.
const SEGMENT_WORK: f64 = 16.0;
/// How many canvases before the origin of the pixmap it draws on resvg lets a
/// layer start, and how many canvases wide and high it lets the layer be.
const LAYER_START_CANVASES: f64 = 2.0;
const LAYER_CANVASES: f64 = 5.0;
/// Bytes of a pixel in a pixmap and in an alpha mask.
const PIXMAP_BYTES: f64 = 4.0;
const MASK_BYTES: f64 = 1.0;

/// Fails when drawing `tree` with `transform` on a canvas of `canvas` pixels
/// would ask for more work or memory than a picture may use, and otherwise
/// returns the work drawing it asks for, in pixel operations.
pub(crate) fn check(
    tree: &usvg::Tree,
    transform: usvg::Transform,
    canvas: (u32, u32),
) -> Result<u64, SvgError> {
    let canvas = (f64::from(canvas.0), f64::from(canvas.1));
    let mut meter = Meter {
        canvas,
        work: 0.0,
        held: 0.0,
    };
    meter.nodes(tree.root(), transform, Area::of_size(canvas))?;
    Ok(meter.work as u64)
}

/// Pixels of a pixmap, in the coordinates that the transforms of the walk
/// lead to. resvg shifts each layer so that it starts at its own origin; the
/// walk keeps the coordinates of the pixmap below instead, which moves every
/// shape and layer by the same amount and so changes no area.
#[derive(Clone, Copy, Debug)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    fn of_size((width, height): (f64, f64)) -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: height,
        }
    }

    fn pixels(self) -> f64 {
        (self.right - self.left).max(0.0) * (self.bottom - self.top).max(0.0)
    }

    /// The part of `self` that lies within `other`, if any.
    fn within(self, other: Self) -> Option<Self> {
        let area = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }

    /// Where `rect`, in the coordinates `transform` starts from, lies.
    fn of_rect(rect: usvg::Rect, transform: usvg::Transform) -> Option<Self> {
        let rect = rect.transform(transform)?;
        Some(Self {
            left: f64::from(rect.left()),
            top: f64::from(rect.top()),
            right: f64::from(rect.right()),
            bottom: f64::from(rect.bottom()),
        })
    }
}

struct Meter {
    canvas: (f64, f64),
    /// The work charged so far, in pixel operations.
    work: f64,
    /// The bytes of the buffers alive at the point the walk has reached.
    held: f64,
}

impl Meter {
    fn charge(&mut self, work: f64) -> Result<(), SvgError> {
        self.work += work;
        if self.work > MAX_DRAW_WORK as f64 {
            return Err(SvgError::DrawLimitExceeded {
                budget: SvgDrawBudget::Work,
                requested: self.work as u64,
                limit: MAX_DRAW_WORK,
            });
        }
        Ok(())
    }

    /// Holds `bytes` more until the matching [`Self::release`].
    fn hold(&mut self, bytes: f64) -> Result<(), SvgError> {
        self.held += bytes;
        if self.held > MAX_HELD_BYTES as f64 {
            return Err(SvgError::DrawLimitExceeded {
                budget: SvgDrawBudget::HeldBytes,
                requested: self.held as u64,
                limit: MAX_HELD_BYTES,
            });
        }
        Ok(())
    }

    fn release(&mut self, bytes: f64) {
        self.held -= bytes;
    }

    /// Charges the children of `group`, drawn with `transform` on a pixmap of
    /// `target` pixels.
    fn nodes(
        &mut self,
        group: &usvg::Group,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        for node in group.children() {
            self.node(node, transform, target)?;
        }
        Ok(())
    }

    fn node(
        &mut self,
        node: &Node,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        self.charge(NODE_WORK)?;
        match node {
            Node::Group(group) => self.group(group, transform, target),
            Node::Text(text) => self.group(text.flattened(), transform, target),
            Node::Path(path) if path.is_visible() => self.path(path, transform, target),
            // A hidden shape draws nothing, and the raster path takes no
            // document with pictures.
            Node::Path(_) | Node::Image(_) => Ok(()),
        }
    }

    /// Charges `group` as resvg draws it: on its own layer when it is
    /// isolated, otherwise straight on `target`.
    fn group(
        &mut self,
        group: &usvg::Group,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        let transform = transform.pre_concat(group.transform());
        if !group.should_isolate() {
            return self.nodes(group, transform, target);
        }
        let Some(layer) = self.layer(group, transform, target) else {
            // resvg draws nothing for a group it cannot place.
            return Ok(());
        };
        let pixels = layer.pixels();
        let bytes = pixels * PIXMAP_BYTES;
        self.hold(bytes)?;
        // Clearing the layer, and drawing it on `target` at the end.
        self.charge(2.0 * pixels)?;
        self.nodes(group, transform, layer)?;
        if let Some(clip) = group.clip_path() {
            self.clip_path(clip, transform, layer)?;
        }
        if let Some(mask) = group.mask() {
            self.mask(mask, transform, layer)?;
        }
        self.release(bytes);
        Ok(())
    }

    /// The layer resvg draws an isolated `group` on: its layer bounds rounded
    /// out, by two more pixels on each side when it has no filters, within
    /// the reach resvg allows from the origin of `target`.
    fn layer(&self, group: &usvg::Group, transform: usvg::Transform, target: Area) -> Option<Area> {
        let bounds = Area::of_rect(group.layer_bounding_box().to_rect(), transform)?;
        let margin = if group.filters().is_empty() { 2.0 } else { 0.0 };
        let rounded = Area {
            left: bounds.left.floor() - margin,
            top: bounds.top.floor() - margin,
            right: bounds.right.ceil().max(bounds.left.floor() + 1.0) + margin,
            bottom: bounds.bottom.ceil().max(bounds.top.floor() + 1.0) + margin,
        };
        let reach = Area {
            left: target.left - LAYER_START_CANVASES * self.canvas.0,
            top: target.top - LAYER_START_CANVASES * self.canvas.1,
            right: target.left + (LAYER_CANVASES - LAYER_START_CANVASES) * self.canvas.0,
            bottom: target.top + (LAYER_CANVASES - LAYER_START_CANVASES) * self.canvas.1,
        };
        rounded.within(reach)
    }

    /// Charges the clip path resvg applies to `layer`: a buffer of the
    /// layer's size that it fills, draws the clip shapes on, turns into a
    /// mask and applies, after it applies the clip path of the clip path
    /// with that buffer still held.
    fn clip_path(
        &mut self,
        clip: &usvg::ClipPath,
        transform: usvg::Transform,
        layer: Area,
    ) -> Result<(), SvgError> {
        self.charge(NODE_WORK)?;
        let pixels = layer.pixels();
        let bytes = pixels * PIXMAP_BYTES;
        self.hold(bytes)?;
        self.charge(pixels)?;
        self.clip_shapes(clip.root(), transform.pre_concat(clip.transform()), layer)?;
        if let Some(inner) = clip.clip_path() {
            self.clip_path(inner, transform, layer)?;
        }
        self.mask_from_buffer(pixels)?;
        self.release(bytes);
        Ok(())
    }

    /// Charges the shapes of a clip path, which resvg only fills, and draws
    /// on a buffer of their own when a group in them has a clip path.
    fn clip_shapes(
        &mut self,
        group: &usvg::Group,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        for node in group.children() {
            self.charge(NODE_WORK)?;
            match node {
                Node::Path(path) if path.is_visible() => {
                    self.fill(path, transform, target)?;
                }
                Node::Text(text) => self.clip_shapes(text.flattened(), transform, target)?,
                Node::Group(inner) => {
                    // A group with a clip path of its own is drawn on a
                    // buffer of its own, clipped, and drawn back.
                    let transform = transform.pre_concat(inner.transform());
                    let clip = inner.clip_path();
                    let pixels = clip.map_or(0.0, |_| target.pixels());
                    let bytes = pixels * PIXMAP_BYTES;
                    self.hold(bytes)?;
                    self.clip_shapes(inner, transform, target)?;
                    clip.map_or(Ok(()), |clip| self.clip_path(clip, transform, target))?;
                    self.charge(pixels)?;
                    self.release(bytes);
                }
                Node::Path(_) | Node::Image(_) => {}
            }
        }
        Ok(())
    }

    /// Charges the mask resvg applies to `layer`: a buffer of the layer's
    /// size and an alpha mask of the mask region that the mask content is
    /// drawn on, kept while the mask of the mask is applied.
    fn mask(
        &mut self,
        mask: &usvg::Mask,
        transform: usvg::Transform,
        layer: Area,
    ) -> Result<(), SvgError> {
        self.charge(NODE_WORK)?;
        let pixels = layer.pixels();
        let bytes = pixels * PIXMAP_BYTES;
        self.hold(bytes)?;
        let region = pixels * MASK_BYTES;
        self.hold(region)?;
        // Filling the region, drawing the content, and applying the region.
        self.charge(2.0 * pixels)?;
        self.nodes(mask.root(), transform, layer)?;
        self.release(region);
        if let Some(inner) = mask.mask() {
            self.mask(inner, transform, layer)?;
        }
        self.mask_from_buffer(pixels)?;
        self.release(bytes);
        Ok(())
    }

    /// Charges turning a buffer of `pixels` into an alpha mask and applying it
    /// to the layer.
    fn mask_from_buffer(&mut self, pixels: f64) -> Result<(), SvgError> {
        let bytes = pixels * MASK_BYTES;
        self.hold(bytes)?;
        self.charge(2.0 * pixels)?;
        self.release(bytes);
        Ok(())
    }

    /// Charges filling and stroking `path` on `target`.
    fn path(
        &mut self,
        path: &usvg::Path,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        // `resvg` fills nothing, and makes no pattern tile, for a path with no
        // width or no height.
        let bounds = path.data().bounds();
        let fills = bounds.width() != 0.0 && bounds.height() != 0.0;
        if let Some(fill) = path.fill().filter(|_| fills) {
            self.paint(fill.paint(), transform)?;
            self.fill(path, transform, target)?;
        }
        if let Some(stroke) = path.stroke() {
            self.paint(stroke.paint(), transform)?;
            let bounds = Area::of_rect(path.stroke_bounding_box(), transform);
            self.shape(path, bounds, target)?;
        }
        Ok(())
    }

    /// Charges filling `path` on `target`.
    fn fill(
        &mut self,
        path: &usvg::Path,
        transform: usvg::Transform,
        target: Area,
    ) -> Result<(), SvgError> {
        let bounds = Area::of_rect(path.data().bounds(), transform);
        self.shape(path, bounds, target)
    }

    /// Charges drawing the segments of `path` over the pixels of `bounds` that
    /// `target` holds.
    fn shape(
        &mut self,
        path: &usvg::Path,
        bounds: Option<Area>,
        target: Area,
    ) -> Result<(), SvgError> {
        let covered = bounds
            .and_then(|bounds| bounds.within(target))
            .map_or(0.0, Area::pixels);
        self.charge(covered + SEGMENT_WORK * path.data().len() as f64)
    }

    /// Charges the tile resvg draws for `paint` when it is a pattern: a
    /// pixmap of the pattern's size at the scale of `transform` and its own,
    /// which it draws the pattern's content on, again for every shape.
    fn paint(&mut self, paint: &Paint, transform: usvg::Transform) -> Result<(), SvgError> {
        let Paint::Pattern(pattern) = paint else {
            return Ok(());
        };
        let (scale_x, scale_y) = transform.pre_concat(pattern.transform()).get_scale();
        let rect = pattern.rect();
        let size = (
            (f64::from(rect.width()) * f64::from(scale_x)).round(),
            (f64::from(rect.height()) * f64::from(scale_y)).round(),
        );
        if size.0 < 1.0 || size.1 < 1.0 {
            // resvg draws no tile.
            return Ok(());
        }
        let tile = Area::of_size(size);
        let pixels = tile.pixels();
        let bytes = pixels * PIXMAP_BYTES;
        self.hold(bytes)?;
        self.charge(pixels)?;
        let scale = usvg::Transform::from_scale(scale_x, scale_y);
        self.nodes(pattern.root(), scale, tile)?;
        self.release(bytes);
        Ok(())
    }
}
