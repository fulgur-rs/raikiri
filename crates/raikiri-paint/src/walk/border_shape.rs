//! The border of a box with a `border-shape` (CSS Borders 4 §6
//! <https://drafts.csswg.org/css-borders-4/#border-shape>): a stroke along a
//! single shape, or the area between two.

use kurbo::{Affine, BezPath, Cap, Join, PathEl, Rect, Shape, Stroke, StrokeOpts};
use peniko::Fill;
use raikiri_style::ComputedValues;
use raikiri_style::property::{BorderColor, BorderStyle, Direction, WritingMode};
use raikiri_style::resolve::ComputedBorder;

use super::compositing::{BorderShapePaths, ClipShape};
use super::element_box::ElementBox;
use super::{PaintScene, PaintWalk, css_color};

impl<'w, S: PaintScene> PaintWalk<'w, S> {
    /// The paths of the `border-shape` of `element` for its border box
    /// `(x, y, width, height)`, or `None` when it has none.
    pub(super) fn border_shape_paths(
        &self,
        element: &ElementBox<'w>,
        (x, y, width, height): (f32, f32, f32, f32),
    ) -> Option<BorderShapePaths> {
        let layout = element.layout;
        let boxes = super::compositing::ReferenceBoxes {
            border_box: Rect::new(
                f64::from(x),
                f64::from(y),
                f64::from(x + width),
                f64::from(y + height),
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
        super::compositing::border_shape_paths(element.cv, &boxes, root, viewport)
    }
}

/// Paint the border `paths` of a box with the style `cv`: the area between
/// two shapes, or a stroke along one as wide as the relevant side's border,
/// in the color of that side (CSS Borders 4 §6.2).
pub(super) fn paint_shaped_border(
    scene: &mut impl PaintScene,
    cv: &ComputedValues,
    paths: &BorderShapePaths,
) {
    let side = relevant_side(cv);
    let color = match side.color {
        BorderColor::Resolved(color) => color,
        _ => cv.color,
    };
    if color.a == 0 {
        return;
    }
    let color = css_color(color);
    match &paths.inner {
        Some((inner, _)) => {
            // The area inside the outer shape and outside the inner one,
            // inside a clip to the outer shape.
            push_shape_clip(scene, &paths.outer);
            let cut = cut_out(&paths.outer.0, inner);
            scene.fill(Fill::EvenOdd, Affine::IDENTITY, color, None, &cut);
            scene.pop_layer();
        }
        None => {
            let width = f64::from(side.width().px());
            if width > 0.0 {
                scene.stroke(
                    &shape_stroke(&paths.outer.0, width),
                    Affine::IDENTITY,
                    color,
                    None,
                    &paths.outer.0,
                );
            }
        }
    }
}

/// Clip to the area the border of a box with the style `cv` and the
/// `border-shape` `paths` covers, which a `border-area` background is
/// clipped to (CSS Backgrounds 4 §2.1). Returns how many clips were pushed
/// and the bounds of the area, out to whole pixels so that a layer painted
/// over them covers no pixel of the area in part.
pub(super) fn push_border_area_clip(
    scene: &mut impl PaintScene,
    cv: &ComputedValues,
    paths: &BorderShapePaths,
) -> (usize, Rect) {
    match &paths.inner {
        Some((inner, _)) => {
            push_shape_clip(scene, &paths.outer);
            push_shape_clip(scene, &(cut_out(&paths.outer.0, inner), Fill::EvenOdd));
            (2, paths.outer.0.bounding_box().expand())
        }
        None => {
            let width = f64::from(relevant_side(cv).width().px());
            let band = kurbo::stroke(
                paths.outer.0.iter(),
                &shape_stroke(&paths.outer.0, width),
                &StrokeOpts::default(),
                0.1,
            );
            let bounds = band.bounding_box().expand();
            push_shape_clip(scene, &(band, Fill::NonZero));
            (1, bounds)
        }
    }
}

/// The stroke `width` wide along the shape `path`, as a single shape's
/// border paints it. A shape of straight edges keeps sharp corners however
/// acute; one with curves is mitred to the usual limit, as in Chromium.
fn shape_stroke(path: &BezPath, width: f64) -> Stroke {
    let straight = path
        .elements()
        .iter()
        .all(|element| !matches!(element, PathEl::QuadTo(..) | PathEl::CurveTo(..)));
    let miter_limit = if straight { 1e10 } else { 4.0 };
    Stroke::new(width)
        .with_join(Join::Miter)
        .with_miter_limit(miter_limit)
        .with_caps(Cap::Butt)
}

/// The shape `inner` cut out of a rectangle around it and `outer`, filled
/// with the even-odd rule: inside a clip to `outer`, the area between them.
/// The rectangle lies on whole pixels clear of both, so that its edges
/// cover no pixel in part.
fn cut_out(outer: &BezPath, inner: &BezPath) -> BezPath {
    let around = outer
        .bounding_box()
        .union(inner.bounding_box())
        .inflate(1.0, 1.0)
        .expand();
    let mut cut = around.to_path(0.1);
    cut.extend(inner.iter());
    cut
}

/// Clip to the shape `(path, rule)`.
pub(super) fn push_shape_clip(scene: &mut impl PaintScene, (path, rule): &ClipShape) {
    // The CPU renderer clips a layer with the fill rule of the last fill,
    // which an empty fill sets.
    scene.fill(
        *rule,
        Affine::IDENTITY,
        peniko::Color::TRANSPARENT,
        None,
        &Rect::ZERO,
    );
    scene.push_clip_layer(Affine::IDENTITY, path);
}

/// Clip the overflow of a block to the shape `shape` its `border-shape`
/// gives, in place of its clip rectangle `clip`, and return that rectangle.
pub(super) fn push_overflow_shape(
    scene: &mut impl PaintScene,
    shape: &ClipShape,
    clip: raikiri_traits::PaintClip,
) -> Rect {
    push_shape_clip(scene, shape);
    let rect = clip.rect;
    Rect::new(
        f64::from(rect.x),
        f64::from(rect.y),
        f64::from(rect.x + rect.width),
        f64::from(rect.y + rect.height),
    )
}

/// The relevant side for the border shape of a box with the style `cv`: the
/// first of its block-start, inline-start, block-end and inline-end sides
/// whose style is not `none`, or its block-start side (CSS Borders 4 §6.6).
pub(super) fn relevant_side(cv: &ComputedValues) -> &ComputedBorder {
    let border = &cv.border;
    let rtl = cv.direction == Direction::Rtl;
    // The physical sides in logical order: block-start, inline-start,
    // block-end and inline-end.
    let (top, right, bottom, left) = (&border.top, &border.right, &border.bottom, &border.left);
    let sides = match cv.cssom_writing_mode {
        WritingMode::VerticalRl | WritingMode::SidewaysRl => {
            if rtl {
                [right, bottom, left, top]
            } else {
                [right, top, left, bottom]
            }
        }
        WritingMode::VerticalLr => {
            if rtl {
                [left, bottom, right, top]
            } else {
                [left, top, right, bottom]
            }
        }
        WritingMode::SidewaysLr => {
            if rtl {
                [left, top, right, bottom]
            } else {
                [left, bottom, right, top]
            }
        }
        _ => {
            if rtl {
                [top, right, bottom, left]
            } else {
                [top, left, bottom, right]
            }
        }
    };
    sides
        .into_iter()
        .find(|side| side.style() != BorderStyle::None)
        .unwrap_or(sides[0])
}
