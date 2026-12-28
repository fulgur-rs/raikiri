//! The float area of a float with `shape-outside` (CSS Shapes 1 §3, §4):
//! the shape that the lines beside the float wrap around, in place of its
//! margin box.

use crate::shape_geometry::{ResolvedShape, ShapeLengths, resolve_basic_shape};
use kurbo::{BezPath, PathEl, Point, Rect, Shape};
use raikiri_layout_geometry::Edges;
use raikiri_style::property::{ShapeBox, ShapeOutside, WritingMode};
use raikiri_style::{ComputedValues, ResolveContext, used_line_height_length};

use super::protocol::FloatDirection;

/// How far apart the points of a curve are flattened, in px.
const TOLERANCE: f64 = 0.002;

/// The flattening tolerance for a curve `extent` px across: [`TOLERANCE`],
/// relaxed for a huge curve so that it flattens into a bounded number of
/// points (a millionth of its size, under a pixel for any shape a page can
/// show whole).
fn tolerance(extent: f64) -> f64 {
    TOLERANCE.max(extent.abs() * 1e-6)
}

/// The longest step between the points of an outline that `shape-margin`
/// rounds, in px.
const MARGIN_STEP: f32 = 0.25;

/// The most points one segment of an outline is sampled at for
/// `shape-margin`, which bounds the work a very wide margin box takes.
const MAX_MARGIN_STEPS: f32 = 4096.0;

/// The float area of one float, in the coordinates of its margin box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FloatShape {
    /// The outline of the shape, flattened into closed polygons.
    outlines: Vec<Vec<(f32, f32)>>,
    /// The `shape-margin` around the outline.
    margin: f32,
    /// The size of the margin box, which clips the float area.
    size: (f32, f32),
}

/// The decoded image of an image shape, and whether it is stretched over
/// the content box, as the picture of an `<img>` is. Any other float
/// places it at its natural size at the start of its content box, as
/// Chromium does.
#[derive(Clone, Copy)]
pub(crate) struct ShapeImage<'a> {
    pub(crate) pixels: &'a raikiri_traits::DecodedImage,
    /// The natural dimensions of an image drawn at its concrete object
    /// size, or `None` for one stretched over the content box.
    pub(crate) natural: Option<raikiri_traits::ImageIntrinsicSize>,
}

/// What sizes the boxes of a float.
pub(crate) struct FloatBoxes {
    /// The margin-box size.
    pub(crate) size: (f32, f32),
    /// The margins.
    pub(crate) margin: Edges<f32>,
    /// The width of the containing block, which percentages of the padding
    /// and of `shape-margin` resolve against.
    pub(crate) containing_width: f32,
}

/// The axes a block container lays its floats out on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlowAxes {
    /// The physical axes, in `horizontal-tb`.
    Physical,
    /// The physical axes swapped, in a vertical writing mode: x is the
    /// inline axis, down the physical y axis, and y the block axis, from the
    /// physical right edge when `right_to_left` (as in `vertical-rl`) or from
    /// the left edge (as in `vertical-lr`). The inline axis runs up from the
    /// physical bottom instead when `from_bottom`, as the lines of a
    /// `sideways-lr` paragraph measure it from their line-left edge.
    Swapped {
        right_to_left: bool,
        from_bottom: bool,
    },
}

impl FlowAxes {
    /// The axes of a container in the writing mode `mode`. The swapped axes
    /// put the physical top at the left even in `sideways-lr`, whose
    /// line-left side is its physical bottom: its floats change sides there
    /// instead.
    pub(crate) fn of(mode: WritingMode) -> Self {
        match mode {
            WritingMode::HorizontalTb => Self::Physical,
            WritingMode::VerticalRl | WritingMode::SidewaysRl => Self::Swapped {
                right_to_left: true,
                from_bottom: false,
            },
            _ => Self::Swapped {
                right_to_left: false,
                from_bottom: false,
            },
        }
    }
}

impl FloatBoxes {
    /// The physical boxes of a float laid out on `axes`, where its margin box
    /// is `size` and its margins `margin` on those axes. On swapped axes the
    /// top is the block-start side and the left the inline-start side, the
    /// physical top.
    pub(crate) fn physical(
        size: (f32, f32),
        margin: Edges<f32>,
        containing_width: f32,
        axes: FlowAxes,
    ) -> Self {
        let FlowAxes::Swapped { right_to_left, .. } = axes else {
            return Self {
                size,
                margin,
                containing_width,
            };
        };
        let (block_start, block_end) = (margin.top, margin.bottom);
        Self {
            size: (size.1, size.0),
            margin: Edges {
                top: margin.left,
                bottom: margin.right,
                left: if right_to_left {
                    block_end
                } else {
                    block_start
                },
                right: if right_to_left {
                    block_start
                } else {
                    block_end
                },
            },
            containing_width,
        }
    }
}

impl FloatShape {
    /// The float area of the float styled `cv`, or `None` when it is the
    /// margin box. `root` is the style of the root element, which `rem` and
    /// `rlh` lengths resolve against, and `image` the image of an image
    /// shape.
    pub(crate) fn of(
        cv: &ComputedValues,
        root: &ComputedValues,
        boxes: &FloatBoxes,
        image: Option<ShapeImage<'_>>,
    ) -> Option<Self> {
        let context = ResolveContext::with_root_line_height(
            root.font_size,
            used_line_height_length(root.line_height, root.font_size),
        );
        let lengths = ShapeLengths {
            font_size: cv.font_size,
            line_height: used_line_height_length(cv.line_height, cv.font_size),
            context: &context,
        };
        let path = match &cv.shape_outside {
            ShapeOutside::Box(shape_box) => {
                let (rect, radii) = reference_box(cv, boxes, *shape_box);
                rounded_rect(rect, radii)
            }
            ShapeOutside::Shape { shape, reference } => {
                let (rect, _) = reference_box(cv, boxes, reference.unwrap_or(ShapeBox::MarginBox));
                match resolve_basic_shape(shape, rect, &lengths)? {
                    ResolvedShape::Inset { rect, radii } => rounded_rect(rect, radii),
                    ResolvedShape::Circle { center, radius } => {
                        kurbo::Circle::new(center, radius).to_path(tolerance(radius))
                    }
                    ResolvedShape::Ellipse { center, radii } => {
                        kurbo::Ellipse::new(center, radii, 0.0)
                            .to_path(tolerance(radii.0.max(radii.1)))
                    }
                    ResolvedShape::Polygon(points, _) => polygon(&points),
                    resolved => {
                        // Kept on one line: its `else` only serves shapes that
                        // a later version may add.
                        #[rustfmt::skip]
                        let ResolvedShape::Path(path, _) = resolved else { return None };
                        path
                    }
                }
            }
            ShapeOutside::Image(_) => {
                let image = image?;
                let (mut rect, _) = reference_box(cv, boxes, ShapeBox::ContentBox);
                // An image with no natural size takes it from the content
                // box (CSS Images 3 §5.3). One with no ratio either keeps
                // the lengths it was drawn with, one pixel to a CSS pixel.
                if let Some(natural) = image.natural {
                    let size = if natural.aspect_ratio.is_none()
                        && (natural.width.is_none() || natural.height.is_none())
                    {
                        (
                            f64::from(image.pixels.width),
                            f64::from(image.pixels.height),
                        )
                    } else {
                        crate::image_geometry::default_sized_object(
                            natural,
                            (rect.width(), rect.height()),
                        )
                    };
                    rect = Rect::from_origin_size(rect.origin(), size);
                }
                image_path(image.pixels, rect, cv.shape_image_threshold)
            }
            _ => return None,
        };
        let margin = lengths
            .px(cv.shape_margin, f64::from(boxes.containing_width))
            .max(0.0) as f32;
        // A shape with no area and no margin to widen it, as a circle of
        // radius zero or a polygon on a line, is an empty float area that takes no room from the
        // lines (Chromium leaves them where they would be with no float).
        let bounds = kurbo::Shape::bounding_box(&path);
        let outlines = if margin == 0.0 && (bounds.width() < 1e-6 || bounds.height() < 1e-6) {
            Vec::new()
        } else {
            flatten(&path)
        };
        Some(Self {
            outlines,
            margin,
            size: boxes.size,
        })
    }

    /// The float area as the lines of a vertical writing mode see it, from
    /// the area in physical coordinates: the inline axis is the physical y
    /// axis, and the block axis runs from the physical right edge of the
    /// margin box when `right_to_left` (as in `vertical-rl`), or from its left
    /// edge otherwise. Its width is then its inline size (CSS Writing Modes 4
    /// §7.1), as on the swapped axes a vertical block container lays out its
    /// floats on.
    fn transposed(mut self, right_to_left: bool, from_bottom: bool) -> Self {
        let (width, height) = self.size;
        for outline in &mut self.outlines {
            for point in outline.iter_mut() {
                let block = if right_to_left {
                    width - point.0
                } else {
                    point.0
                };
                let inline = if from_bottom {
                    height - point.1
                } else {
                    point.1
                };
                *point = (inline, block);
            }
        }
        self.size = (self.size.1, self.size.0);
        self
    }

    /// [`Self::of`] for the element `node` of `doc`.
    pub(crate) fn of_node(
        cascade: &raikiri_style::CascadeResult,
        doc: &crate::Document,
        node: usize,
        boxes: &FloatBoxes,
    ) -> Option<Self> {
        let cv = cascade.computed.get(node)?;
        if matches!(cv.shape_outside, ShapeOutside::None) {
            return None;
        }
        let root = doc
            .document_element_index()
            .and_then(|root| cascade.computed.get(root))
            .unwrap_or(cv);
        let stretched = doc.get_node(node).and_then(|node| node.tag_name()) == Some("img");
        let image = doc.shape_image(node).map(|(pixels, natural)| ShapeImage {
            pixels,
            natural: (!stretched).then_some(natural),
        });
        Self::of(cv, root, boxes, image)
    }

    /// [`Self::of_node`] for a float, whose physical boxes are `boxes`, in
    /// the coordinates of the `axes` its container lays it out on.
    pub(crate) fn in_flow(
        cascade: &raikiri_style::CascadeResult,
        doc: &crate::Document,
        node: usize,
        boxes: &FloatBoxes,
        axes: FlowAxes,
    ) -> Option<Self> {
        let shape = Self::of_node(cascade, doc, node, boxes)?;
        Some(match axes {
            FlowAxes::Physical => shape,
            FlowAxes::Swapped {
                right_to_left,
                from_bottom,
            } => shape.transposed(right_to_left, from_bottom),
        })
    }

    /// The edge of the float area that faces the lines, from the margin-box
    /// left edge, over the band from `top` to `bottom` below the margin-box
    /// top: the right-most point of the area for a left float, the left-most
    /// one for a right float. `None` when no part of the area is in the band,
    /// so that the float takes no room from a line there.
    pub(crate) fn inline_edge(
        &self,
        top: f32,
        bottom: f32,
        direction: FloatDirection,
    ) -> Option<f32> {
        // The margin box clips the area.
        let (top, bottom) = (top.max(0.0), bottom.min(self.size.1));
        if bottom < top {
            return None;
        }
        let left = direction == FloatDirection::Left;
        let margin = self.margin;
        let mut edge: Option<f32> = None;
        let mut take = |x: f32| {
            edge = Some(match edge {
                None => x,
                Some(edge) if left => edge.max(x),
                Some(edge) => edge.min(x),
            });
        };
        // How far the margin reaches out sideways from a point of the
        // outline at `y`, or `None` when it does not reach the band.
        let reach = |y: f32| {
            let off = (top - y).max(y - bottom).max(0.0);
            (off <= margin).then(|| (margin * margin - off * off).max(0.0).sqrt())
        };
        let (low, high) = (top - margin, bottom + margin);
        for outline in &self.outlines {
            for (index, &start) in outline.iter().enumerate() {
                let end = outline[(index + 1) % outline.len()];
                let Some((a, b)) = clip_segment(start, end, low, high) else {
                    continue;
                };
                // Past a side of the margin box by more than the margin, a
                // segment takes room up to that side whatever its length, so
                // only the part across the box is sampled.
                let (lo, hi) = (-margin, self.size.0.max(0.0) + margin);
                let (across, below, above) = clip_across(a, b, lo, hi);
                below.then(|| take(lo));
                above.then(|| take(hi));
                let Some((a, b)) = across else {
                    continue;
                };
                let steps = if margin > 0.0 {
                    ((b.0 - a.0).hypot(b.1 - a.1) / MARGIN_STEP)
                        .ceil()
                        .clamp(1.0, MAX_MARGIN_STEPS) as usize
                } else {
                    1
                };
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    reach(y)
                        .into_iter()
                        .for_each(|reach| take(if left { x + reach } else { x - reach }));
                }
            }
        }
        // An area past the side of the margin box still takes room up to it,
        // as in Chromium. Negative margins can leave the box no width.
        edge.map(|edge| edge.min(self.size.0).max(0.0))
    }
}

/// The float area that `image` gives when it is drawn over `rect` (CSS
/// Shapes 1 §4.1): the pixels whose alpha is above `threshold`. Only
/// the extent of each row matters to the lines beside the float, so each run
/// of rows with the same extent becomes one rectangle.
fn image_path(image: &raikiri_traits::DecodedImage, rect: Rect, threshold: f32) -> BezPath {
    let (width, height) = (image.width as usize, image.height as usize);
    let mut path = BezPath::new();
    let (scale_x, scale_y) = (rect.width() / width as f64, rect.height() / height as f64);
    let limit = threshold.clamp(0.0, 1.0) * 255.0;
    let extent = |row: usize| {
        let pixels = image.rgba.get(row * width * 4..(row + 1) * width * 4)?;
        let opaque = |x: &usize| f32::from(pixels[x * 4 + 3]) > limit;
        let first = (0..width).find(opaque)?;
        let last = (0..width).rev().find(opaque)?;
        Some((first, last + 1))
    };
    let mut row = 0;
    while row < height {
        let Some(span) = extent(row) else {
            row += 1;
            continue;
        };
        let start = row;
        while row < height && extent(row) == Some(span) {
            row += 1;
        }
        path.extend(
            Rect::new(
                rect.x0 + span.0 as f64 * scale_x,
                rect.y0 + start as f64 * scale_y,
                rect.x0 + span.1 as f64 * scale_x,
                rect.y0 + row as f64 * scale_y,
            )
            .path_elements(TOLERANCE),
        );
    }
    path
}

/// The box `shape_box` of the float with `boxes`, in the coordinates of its
/// margin box, and its used corner radii.
fn reference_box(
    cv: &ComputedValues,
    boxes: &FloatBoxes,
    shape_box: ShapeBox,
) -> (Rect, [[f64; 2]; 4]) {
    let margin = boxes.margin;
    let border_box = Rect::new(
        f64::from(margin.left),
        f64::from(margin.top),
        f64::from(boxes.size.0 - margin.right),
        f64::from(boxes.size.1 - margin.bottom),
    );
    let border = [
        cv.border.top.width().px(),
        cv.border.right.width().px(),
        cv.border.bottom.width().px(),
        cv.border.left.width().px(),
    ];
    let basis = boxes.containing_width;
    let padding = [
        cv.padding.top.resolve(basis),
        cv.padding.right.resolve(basis),
        cv.padding.bottom.resolve(basis),
        cv.padding.left.resolve(basis),
    ];
    // Top, right, bottom and left: how far the box is out from the border box.
    let out: [f32; 4] = match shape_box {
        ShapeBox::MarginBox => [margin.top, margin.right, margin.bottom, margin.left],
        ShapeBox::BorderBox => [0.0; 4],
        ShapeBox::PaddingBox => border.map(|width| -width),
        // `content-box`, the innermost box.
        _ => std::array::from_fn(|side| -(border[side] + padding[side])),
    };
    let out = out.map(f64::from);
    let rect = Rect::new(
        border_box.x0 - out[3],
        border_box.y0 - out[0],
        (border_box.x1 + out[1]).max(border_box.x0 - out[3]),
        (border_box.y1 + out[2]).max(border_box.y0 - out[0]),
    );
    // The corners keep the used radii of `border-radius` against the box,
    // as Chromium draws them, rather than the radii CSS Shapes 1 §4.1 grows
    // or shrinks with the margin, border and padding.
    let radii = cv
        .border_radius
        .used(rect.width() as f32, rect.height() as f32)
        .map(|corner| corner.map(f64::from));
    (rect, radii)
}

/// The outline of `rect` with the elliptical corner radii `radii`, clockwise
/// from the top left.
fn rounded_rect(rect: Rect, radii: [[f64; 2]; 4]) -> BezPath {
    let mut path = BezPath::new();
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return path;
    }
    // Each corner's center and the angle its quarter arc starts at.
    let corners = [
        (
            Point::new(rect.x0 + radii[0][0], rect.y0 + radii[0][1]),
            180.0_f64,
        ),
        (
            Point::new(rect.x1 - radii[1][0], rect.y0 + radii[1][1]),
            270.0,
        ),
        (
            Point::new(rect.x1 - radii[2][0], rect.y1 - radii[2][1]),
            0.0,
        ),
        (
            Point::new(rect.x0 + radii[3][0], rect.y1 - radii[3][1]),
            90.0,
        ),
    ];
    for (corner, (center, start)) in corners.into_iter().enumerate() {
        let [x, y] = radii[corner];
        // Enough chords that none is farther than the tolerance from the
        // arc.
        let radius = x.max(y);
        let steps = if radius > TOLERANCE {
            let chord = 2.0 * (1.0 - TOLERANCE / radius).acos();
            (std::f64::consts::FRAC_PI_2 / chord)
                .ceil()
                .clamp(1.0, 1024.0) as usize
        } else {
            1
        };
        for step in 0..=steps {
            let angle = (start + 90.0 * step as f64 / steps as f64).to_radians();
            let point = Point::new(center.x + x * angle.cos(), center.y + y * angle.sin());
            if corner == 0 && step == 0 {
                path.move_to(point);
            } else {
                path.line_to(point);
            }
        }
    }
    path.close_path();
    path
}

/// The outline of the polygon with `points`.
fn polygon(points: &[Point]) -> BezPath {
    let mut path = BezPath::new();
    for (index, &point) in points.iter().enumerate() {
        if index == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close_path();
    path
}

/// `path` flattened into polygons.
fn flatten(path: &BezPath) -> Vec<Vec<(f32, f32)>> {
    let mut outlines: Vec<Vec<(f32, f32)>> = Vec::new();
    let point = |p: Point| (p.x as f32, p.y as f32);
    let bounds = path.control_box();
    let tolerance = tolerance(bounds.width().max(bounds.height()));
    kurbo::flatten(path.iter(), tolerance, |element| match element {
        PathEl::MoveTo(p) => outlines.push(vec![point(p)]),
        // Every outline kurbo flattens starts with a move.
        PathEl::LineTo(p) => outlines
            .last_mut()
            .into_iter()
            .for_each(|outline| outline.push(point(p))),
        _ => {}
    });
    outlines
}

/// The part of the segment from `a` to `b` between `lo` and `hi` across, if
/// any, and whether parts of it lie before `lo` and after `hi`.
#[allow(clippy::type_complexity)]
fn clip_across(
    a: (f32, f32),
    b: (f32, f32),
    lo: f32,
    hi: f32,
) -> (Option<((f32, f32), (f32, f32))>, bool, bool) {
    let (l, r) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let (below, above) = (l.0 < lo, r.0 > hi);
    if r.0 < lo || l.0 > hi {
        return (None, below, above);
    }
    // A segment cut here is not vertical: one end is past a side and the
    // other is not.
    let at = |x: f32| (x, l.1 + (r.1 - l.1) * (x - l.0) / (r.0 - l.0));
    let start = if below { at(lo) } else { l };
    let end = if above { at(hi) } else { r };
    (Some((start, end)), below, above)
}

/// The part of the segment from `a` to `b` between the heights `low` and
/// `high`, if any.
fn clip_segment(
    a: (f32, f32),
    b: (f32, f32),
    low: f32,
    high: f32,
) -> Option<((f32, f32), (f32, f32))> {
    let (a, b) = if a.1 <= b.1 { (a, b) } else { (b, a) };
    // An outline that only touches the edge of a band that has a height is
    // not in it: the area ends where the band starts, or the other way.
    let outside = if high > low {
        b.1 <= low || a.1 >= high
    } else {
        b.1 < low || a.1 > high
    };
    if outside {
        return None;
    }
    // Only a segment that crosses `low` or `high` is cut, so it is not
    // horizontal.
    let at = |y: f32| a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1);
    let start = if a.1 < low { (at(low), low) } else { a };
    let end = if b.1 > high { (at(high), high) } else { b };
    Some((start, end))
}

#[cfg(test)]
mod tests;
