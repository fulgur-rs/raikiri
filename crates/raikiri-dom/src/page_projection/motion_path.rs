//! The offset transform of CSS Motion Path 1: where `offset-path`,
//! `offset-distance`, `offset-position`, `offset-anchor` and
//! `offset-rotate` move and turn an element.
//!
//! The path is laid in the reference box of the element's containing block,
//! so the transform depends on layout. The painter works it out from the
//! layout for the matrix of the transform list to take where
//! [`ComputedTransformFunction::OffsetPath`] stands.
//!
//! [`ComputedTransformFunction::OffsetPath`]: raikiri_style::resolve::ComputedTransformFunction::OffsetPath

use super::paint_transform::{Affine, layout_reference_insets};
use crate::Document;
use crate::image_geometry::position_offset;
use kurbo::{
    Arc, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathEl, PathSeg, Point, Rect, Vec2,
};
use raikiri_style::property::{
    BasicShape, CssPosition, GeometryBox, Length, OffsetPath, OffsetRotateMode, RayFunction,
    RaySize, ShapeRadius,
};
use raikiri_style::resolve::{
    ComputedBorderRadius, ComputedCssPosition, ComputedLength, ComputedLengthPercentage,
    ComputedOffsetAnchor, ComputedOffsetPosition, ResolveContext, resolve_css_position,
    resolve_length_percentage, used_line_height_length,
};
use raikiri_style::{CascadeResult, ComputedValues};

/// How far along a curve its length is measured exactly enough.
const ACCURACY: f64 = 1e-6;

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

/// How closely the cubic curves that stand in for an elliptical arc follow
/// it; a coarse fit would tilt the direction read off the curves.
const ARC_TOLERANCE: f64 = 1e-6;

/// The offset transform of one element, in the coordinates of its border
/// box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MotionOffset {
    /// How far the anchor point moves, to its point on the path.
    shift: Vec2,
    /// The rotation about the anchor point, in degrees.
    angle: f64,
    /// The anchor point less the transform origin, both measured in the
    /// reference box of the element's transform.
    anchor: Vec2,
}

impl MotionOffset {
    /// The offset transform about the transform origin, as the transform
    /// list multiplies it (CSS Transforms 2 §6).
    pub(crate) fn matrix(self) -> Affine {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let to = self.shift + self.anchor;
        Affine::translate(to.x, to.y)
            .then(Affine([cos, sin, -sin, cos, 0.0, 0.0]))
            .then(Affine::translate(-self.anchor.x, -self.anchor.y))
    }
}

/// The offset transform of element `id` about its transform origin, the
/// identity when it has no `offset-path` or no layout.
pub(crate) fn offset_matrix(document: &Document, cascade: &CascadeResult, id: usize) -> Affine {
    let Some(cv) = cascade.computed.get(id) else {
        return Affine::IDENTITY;
    };
    let coord_box = match &cv.offset_path {
        OffsetPath::Ray { coord_box, .. }
        | OffsetPath::Shape { coord_box, .. }
        | OffsetPath::Url { coord_box, .. } => coord_box.unwrap_or(GeometryBox::BorderBox),
        OffsetPath::CoordBox(coord_box) => *coord_box,
        // `none`: the element does not move.
        _ => return Affine::IDENTITY,
    };
    let root = document
        .document_element_index()
        .and_then(|root| cascade.computed.get(root));
    // Viewport units resolve against the page area, the initial containing
    // block.
    let viewport = document
        .nodes
        .initial_containing_block_key()
        .and_then(|key| document.nodes.layout_node(key))
        .map_or((0.0, 0.0), |node| {
            (node.layout.size.width, node.layout.size.height)
        });
    let lengths = Lengths::new(cv, root, viewport);
    element_offset(document, cascade, &lengths, id, cv, coord_box)
        .map_or(Affine::IDENTITY, MotionOffset::matrix)
}

/// What resolves the lengths an element's `offset-path` holds.
struct Lengths {
    font_size: ComputedLength,
    line_height: Option<ComputedLength>,
    context: ResolveContext,
}

impl Lengths {
    fn new(cv: &ComputedValues, root: Option<&ComputedValues>, viewport: (f32, f32)) -> Self {
        let root = root.unwrap_or(cv);
        Self {
            font_size: cv.font_size,
            line_height: used_line_height_length(cv.line_height, cv.font_size),
            context: ResolveContext::with_root_line_height(
                root.font_size,
                used_line_height_length(root.line_height, root.font_size),
            )
            .with_viewport(viewport.0, viewport.1),
        }
    }

    /// `length` in px, a percentage of `basis`.
    fn px(&self, length: Length, basis: f64) -> f64 {
        let value = match resolve_length_percentage(
            length,
            self.font_size,
            self.line_height,
            &self.context,
        ) {
            ComputedLengthPercentage::Px(px) => f64::from(px),
            ComputedLengthPercentage::Percent(percent) => basis * f64::from(percent) / 100.0,
        };
        if value.is_finite() { value } else { 0.0 }
    }

    fn position(&self, position: CssPosition) -> ComputedCssPosition {
        resolve_css_position(position, self.font_size, self.line_height, &self.context)
    }
}

/// The point `position` names in `rect`.
fn point_in(position: ComputedCssPosition, rect: Rect) -> Point {
    Point::new(
        rect.x0 + position_offset(position.horizontal, rect.width()),
        rect.y0 + position_offset(position.vertical, rect.height()),
    )
}

/// The border box layout gave box `id`, in shared flow coordinates. The
/// initial containing block, which has no source node, is the page area
/// at their origin.
fn border_box(document: &Document, id: usize) -> Option<Rect> {
    let size = document.nodes.layout_node(id)?.layout.size;
    let origin = document
        .layout_origin_of(id)
        .unwrap_or(raikiri_layout_geometry::Point { x: 0.0, y: 0.0 });
    Some(Rect::new(
        f64::from(origin.x),
        f64::from(origin.y),
        f64::from(origin.x + size.width),
        f64::from(origin.y + size.height),
    ))
}

/// The containing block of element `id`: the box that holds it when it is
/// out of flow, its parent box otherwise.
fn containing_block(document: &Document, id: usize) -> Option<usize> {
    if let Some(coordinate) = document.oof_coordinates.get(&id) {
        return Some(coordinate.owner);
    }
    document.inclusive_ancestors(id).skip(1).find(|&ancestor| {
        // An ancestor without a box, such as `display: contents`, holds
        // nothing.
        document
            .get_node(ancestor)
            .is_some_and(|node| !node.display().is_inline_flow() && !node.generates_no_box())
    })
}

/// The box `coord_box` names on the containing block `block`, and the
/// corner radii of that box.
fn reference_box(
    document: &Document,
    cascade: &CascadeResult,
    block: usize,
    coord_box: GeometryBox,
) -> Option<(Rect, [[f64; 2]; 4])> {
    let outer = border_box(document, block)?;
    let node = document.nodes.layout_node(block)?;
    let (border, padding) = (node.layout.border, node.layout.padding);
    let grow = match coord_box {
        GeometryBox::PaddingBox => [-border.left, -border.top, -border.right, -border.bottom],
        GeometryBox::ContentBox | GeometryBox::FillBox => [
            -border.left - padding.left,
            -border.top - padding.top,
            -border.right - padding.right,
            -border.bottom - padding.bottom,
        ],
        _ => [0.0; 4],
    }
    .map(f64::from);
    let rect = Rect::new(
        outer.x0 - grow[0],
        outer.y0 - grow[1],
        (outer.x1 + grow[2]).max(outer.x0 - grow[0]),
        (outer.y1 + grow[3]).max(outer.y0 - grow[1]),
    );
    let radii = cascade.computed.get(block).map_or([[0.0; 2]; 4], |cv| {
        let used = cv
            .border_radius
            .used(outer.width() as f32, outer.height() as f32);
        // Each corner shrinks by the edges between the border box and
        // `rect` (CSS Backgrounds 3 §4.3).
        let edges = [(0, 1), (2, 1), (2, 3), (0, 3)];
        std::array::from_fn(|corner| {
            let (x, y) = edges[corner];
            let [rx, ry] = used[corner].map(f64::from);
            [(rx + grow[x]).max(0.0), (ry + grow[y]).max(0.0)]
        })
    });
    Some((rect, radii))
}

/// The offset transform of element `id`, styled `cv`, whose path is laid
/// in `coord_box` of its containing block.
fn element_offset(
    document: &Document,
    cascade: &CascadeResult,
    lengths: &Lengths,
    id: usize,
    cv: &ComputedValues,
    coord_box: GeometryBox,
) -> Option<MotionOffset> {
    let node = document.get_node(id)?;
    let own = border_box(document, id)?;
    // The anchor point and the transform origin are measured in the
    // reference box of the element's transform.
    let insets = layout_reference_insets(cv, &node.layout);
    let transform_box = Rect::new(
        own.x0 + f64::from(insets.left),
        own.y0 + f64::from(insets.top),
        (own.x1 - f64::from(insets.right)).max(own.x0 + f64::from(insets.left)),
        (own.y1 - f64::from(insets.bottom)).max(own.y0 + f64::from(insets.top)),
    );
    let transform_origin = point_in(cv.transform_origin, transform_box);
    let anchor = match cv.offset_anchor {
        ComputedOffsetAnchor::Position(position) => point_in(position, transform_box),
        _ => transform_origin,
    };
    let block = containing_block(document, id)?;
    let (rect, radii) = reference_box(document, cascade, block, coord_box)?;
    // CSS Motion Path 1 §2.2: where a ray or a shape without a position of
    // its own starts.
    let start = match cv.offset_position {
        // `auto` starts where layout put the element's box.
        ComputedOffsetPosition::Auto => own.origin(),
        ComputedOffsetPosition::Position(position) => point_in(position, rect),
        _ => rect.center(),
    };
    let (point, direction) = if let OffsetPath::Ray { ray, .. } = &cv.offset_path {
        ray_point(ray, cv, lengths, rect, start, own.size())
    } else if let OffsetPath::Shape { shape, .. } = &cv.offset_path {
        let (path, closed) = shape_path(shape, lengths, rect, start, own.origin())?;
        path_point(&path, closed, cv)
    } else if let OffsetPath::Url { url, .. } = &cv.offset_path {
        // A reference to anything but an SVG shape element behaves as
        // `path("m 0 0")` (CSS Motion Path 1 §2.1).
        let (path, closed) = svg_shape_path(document, cascade, url, rect.origin())
            .unwrap_or_else(|| (BezPath::from_vec(vec![PathEl::MoveTo(own.origin())]), false));
        path_point(&path, closed, cv)
    } else {
        // A lone `<coord-box>`: the outline of the reference box.
        path_point(&rounded_rect(rect, radii), true, cv)
    };
    let angle = match cv.offset_rotate.mode {
        OffsetRotateMode::Auto => direction + f64::from(cv.offset_rotate.angle.0),
        OffsetRotateMode::Reverse => direction + 180.0 + f64::from(cv.offset_rotate.angle.0),
        _ => f64::from(cv.offset_rotate.angle.0),
    };
    Some(MotionOffset {
        shift: point - anchor,
        angle,
        anchor: anchor - transform_origin,
    })
}

/// The point at `offset-distance` along `ray` from `start`, and the ray's
/// direction in degrees clockwise from the x axis.
fn ray_point(
    ray: &RayFunction,
    cv: &ComputedValues,
    lengths: &Lengths,
    rect: Rect,
    start: Point,
    size: kurbo::Size,
) -> (Point, f64) {
    let start = ray
        .position
        .map_or(start, |position| point_in(lengths.position(position), rect));
    let angle = f64::from(ray.angle.0);
    let (sin, cos) = angle.to_radians().sin_cos();
    let direction = Vec2::new(sin, -cos);
    let mut length = ray_length(ray.size, rect, start, direction);
    if ray.contain {
        // `contain` shortens the ray so the box stays inside the circle
        // the ray sweeps: by half the box's larger side.
        length = (length - size.width.max(size.height) / 2.0).max(0.0);
    }
    let distance = cv.offset_distance.resolve_signed(length);
    (start + direction * distance, angle - 90.0)
}

/// How long a ray of `size` from `start` along `direction` is in `rect`
/// (CSS Motion Path 1 §2.1.1).
fn ray_length(size: RaySize, rect: Rect, start: Point, direction: Vec2) -> f64 {
    let sides = [
        (start.x - rect.x0).abs(),
        (start.x - rect.x1).abs(),
        (start.y - rect.y0).abs(),
        (start.y - rect.y1).abs(),
    ];
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x1, rect.y1),
        Point::new(rect.x0, rect.y1),
    ]
    .map(|corner| corner.distance(start));
    let min = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
    let max = |values: [f64; 4]| values.into_iter().fold(0.0, f64::max);
    match size {
        RaySize::ClosestSide => min(sides),
        RaySize::FarthestSide => max(sides),
        RaySize::ClosestCorner => min(corners),
        RaySize::FarthestCorner => max(corners),
        _ => {
            // `sides`: to where the ray leaves the box, nothing from a
            // start outside it.
            // The box's own edges count as inside it.
            if !(rect.x0..=rect.x1).contains(&start.x) || !(rect.y0..=rect.y1).contains(&start.y) {
                return 0.0;
            }
            // A direction along one axis leaves a rounding residue on the
            // other, which must not count as moving towards that side.
            let along = |from: f64, low: f64, high: f64, step: f64| {
                if step > 1e-9 {
                    (high - from) / step
                } else if step < -1e-9 {
                    (low - from) / step
                } else {
                    f64::INFINITY
                }
            };
            along(start.x, rect.x0, rect.x1, direction.x).min(along(
                start.y,
                rect.y0,
                rect.y1,
                direction.y,
            ))
        }
    }
}

/// The outline of `shape` in `rect`, and whether it is closed. A shape
/// without a position of its own is centered on `start`; the coordinates
/// of a `path()` are measured from `origin`, the element's own box.
fn shape_path(
    shape: &BasicShape,
    lengths: &Lengths,
    rect: Rect,
    start: Point,
    origin: Point,
) -> Option<(BezPath, bool)> {
    let (width, height) = (rect.width(), rect.height());
    let center = |position: Option<CssPosition>| {
        position.map_or(start, |position| point_in(lengths.position(position), rect))
    };
    // The distances from a center to the sides of `rect`: left, right, top
    // and bottom.
    let sides =
        |c: Point| [c.x - rect.x0, rect.x1 - c.x, c.y - rect.y0, rect.y1 - c.y].map(f64::abs);
    // The distance to the closest or farthest corner, which an ellipse takes
    // as both of its radii, as Chromium does.
    let corner = |sides: [f64; 4], pick: fn(f64, f64) -> f64| {
        pick(sides[0], sides[1]).hypot(pick(sides[2], sides[3]))
    };
    let radius =
        |radius: Option<ShapeRadius>, sides: [f64; 4], [near, far]: [f64; 2], basis: f64| {
            match radius {
                Some(ShapeRadius::Length(length)) => lengths.px(length, basis).max(0.0),
                Some(ShapeRadius::FarthestSide) => far,
                Some(ShapeRadius::ClosestCorner) => corner(sides, f64::min),
                Some(ShapeRadius::FarthestCorner) => corner(sides, f64::max),
                _ => near,
            }
        };
    Some(match shape {
        BasicShape::Circle(circle) => {
            let c = center(circle.position);
            let sides = sides(c);
            let basis = width.hypot(height) / std::f64::consts::SQRT_2;
            let near = sides.into_iter().fold(f64::INFINITY, f64::min);
            let far = sides.into_iter().fold(0.0, f64::max);
            let r = radius(circle.radius, sides, [near, far], basis);
            (ellipse(c, r, r), true)
        }
        BasicShape::Ellipse(ellipse_shape) => {
            let c = center(ellipse_shape.position);
            let sides = sides(c);
            let rx = radius(
                ellipse_shape.radius_x,
                sides,
                [sides[0].min(sides[1]), sides[0].max(sides[1])],
                width,
            );
            let ry = radius(
                ellipse_shape.radius_y.or(ellipse_shape
                    .radius_x
                    .filter(|radius| !matches!(radius, ShapeRadius::Length(_)))),
                sides,
                [sides[2].min(sides[3]), sides[2].max(sides[3])],
                height,
            );
            (ellipse(c, rx, ry), true)
        }
        BasicShape::Inset(inset) => {
            let mut top = lengths.px(inset.top, height);
            let mut right = lengths.px(inset.right, width);
            let mut bottom = lengths.px(inset.bottom, height);
            let mut left = lengths.px(inset.left, width);
            // CSS Shapes 1 §3.1: a pair of insets past the dimension scales
            // down in proportion.
            let fit = |start: &mut f64, end: &mut f64, size: f64| {
                let sum = *start + *end;
                if sum > size && sum > 0.0 {
                    *start *= size / sum;
                    *end *= size / sum;
                }
            };
            fit(&mut top, &mut bottom, height);
            fit(&mut left, &mut right, width);
            let x0 = rect.x0 + left;
            let y0 = rect.y0 + top;
            let inner = Rect::new(
                x0,
                y0,
                (rect.x1 - right).max(x0),
                (rect.y1 - bottom).max(y0),
            );
            // Percentages of the radii resolve against the reference box,
            // as the insets do; the overlap rule then scales them down.
            let radii = inset
                .border_radius
                .as_ref()
                .map_or([[0.0; 2]; 4], |radius| {
                    let horizontal = radius
                        .horizontal
                        .map(|length| lengths.px(length, width) as f32);
                    let vertical = radius
                        .vertical
                        .unwrap_or(radius.horizontal)
                        .map(|length| lengths.px(length, height) as f32);
                    ComputedBorderRadius::elliptical(
                        horizontal.map(ComputedLengthPercentage::Px),
                        vertical.map(ComputedLengthPercentage::Px),
                    )
                    .used(inner.width() as f32, inner.height() as f32)
                    .map(|corner| corner.map(f64::from))
                });
            (rounded_rect(inner, radii), true)
        }
        BasicShape::Polygon(polygon) => {
            let mut path = BezPath::new();
            for (index, &(x, y)) in polygon.points.iter().enumerate() {
                let point = Point::new(
                    rect.x0 + lengths.px(x, width),
                    rect.y0 + lengths.px(y, height),
                );
                if index == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.close_path();
            (path, true)
        }
        // `path()`, the one shape left.
        _ => {
            let mut outline = BezPath::from_svg(shape.path_data()?).ok()?;
            let closed = matches!(outline.elements().last(), Some(PathEl::ClosePath));
            outline.apply_affine(kurbo::Affine::translate(origin.to_vec2()));
            (outline, closed)
        }
    })
}

/// The outline of the SVG shape element that `url` names, and whether it
/// is closed (CSS Motion Path 1 §2.1): its user space is the reference box,
/// whose top left corner is `origin`. Lengths other than plain numbers and
/// `px` are not read.
fn svg_shape_path(
    document: &Document,
    cascade: &CascadeResult,
    url: &str,
    origin: Point,
) -> Option<(BezPath, bool)> {
    // Only a fragment of this document names an element here; another
    // document is not loaded.
    let name = url.strip_prefix('#').filter(|name| !name.is_empty())?;
    let id = (0..cascade.computed.len()).find(|&id| {
        document.element_attribute(id, "id") == Some(name)
            && document
                .get_node(id)
                .is_some_and(|node| node.namespace_uri() == Some(SVG_NAMESPACE))
    })?;
    let number = |attribute: &str| {
        document
            .element_attribute(id, attribute)
            .map_or(Some(0.0), |value| {
                value.trim().trim_end_matches("px").parse::<f64>().ok()
            })
            .filter(|value| value.is_finite())
    };
    let points = |closed: bool| -> Option<(BezPath, bool)> {
        let text = document.element_attribute(id, "points")?;
        let numbers: Vec<f64> = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        let mut path = BezPath::new();
        for (index, pair) in numbers.chunks_exact(2).enumerate() {
            let point = Point::new(pair[0], pair[1]);
            if index == 0 {
                path.move_to(point);
            } else {
                path.line_to(point);
            }
        }
        if closed {
            path.close_path();
        }
        Some((path, closed))
    };
    let (mut path, closed) = match document.get_node(id)?.tag_name()? {
        "path" => {
            let path = BezPath::from_svg(document.element_attribute(id, "d")?).ok()?;
            let closed = matches!(path.elements().last(), Some(PathEl::ClosePath));
            (path, closed)
        }
        "rect" => {
            let size = (number("width")?.max(0.0), number("height")?.max(0.0));
            // SVG 2 §10.2: a missing or invalid radius is `auto`, which takes
            // the other's value; each is at most half its side.
            let radius = |attribute: &str| {
                let value = document.element_attribute(id, attribute)?;
                let value = value.trim().trim_end_matches("px").parse::<f64>().ok();
                value.filter(|value| value.is_finite() && *value >= 0.0)
            };
            let (rx, ry) = match (radius("rx"), radius("ry")) {
                (Some(rx), Some(ry)) => (rx, ry),
                (Some(r), None) | (None, Some(r)) => (r, r),
                (None, None) => (0.0, 0.0),
            };
            let corner = [rx.min(size.0 / 2.0), ry.min(size.1 / 2.0)];
            let rect = Rect::from_origin_size((number("x")?, number("y")?), size);
            (rounded_rect(rect, [corner; 4]), true)
        }
        "circle" => {
            let r = number("r")?.max(0.0);
            (
                ellipse(Point::new(number("cx")?, number("cy")?), r, r),
                true,
            )
        }
        "ellipse" => (
            ellipse(
                Point::new(number("cx")?, number("cy")?),
                number("rx")?.max(0.0),
                number("ry")?.max(0.0),
            ),
            true,
        ),
        "line" => {
            let mut path = BezPath::new();
            path.move_to((number("x1")?, number("y1")?));
            path.line_to((number("x2")?, number("y2")?));
            (path, false)
        }
        "polyline" => points(false)?,
        "polygon" => points(true)?,
        _ => return None,
    };
    path.apply_affine(kurbo::Affine::translate(origin.to_vec2()));
    Some((path, closed))
}

/// An ellipse about `center`, from its rightmost point clockwise.
fn ellipse(center: Point, rx: f64, ry: f64) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(center + Vec2::new(rx, 0.0));
    Arc::new(center, (rx, ry), 0.0, std::f64::consts::TAU, 0.0)
        .append_iter(ARC_TOLERANCE)
        .for_each(|element| path.push(element));
    path.close_path();
    path
}

/// `rect` with elliptical corners `radii` (top left, top right, bottom
/// right, bottom left), from the end of the top left corner clockwise.
fn rounded_rect(rect: Rect, radii: [[f64; 2]; 4]) -> BezPath {
    // A corner with either radius zero is square (CSS Backgrounds 3 §5.1).
    let radii = radii.map(|radius| match radius[0] > 0.0 && radius[1] > 0.0 {
        true => radius,
        false => [0.0; 2],
    });
    let [tl, tr, br, bl] = radii;
    let mut path = BezPath::new();
    path.move_to((rect.x0 + tl[0], rect.y0));
    let corner = |path: &mut BezPath, center: Point, radius: [f64; 2], start: f64| {
        if radius[0] > 0.0 {
            Arc::new(
                center,
                (radius[0], radius[1]),
                start,
                std::f64::consts::FRAC_PI_2,
                0.0,
            )
            .append_iter(ARC_TOLERANCE)
            .for_each(|element| path.push(element));
        }
    };
    path.line_to((rect.x1 - tr[0], rect.y0));
    corner(
        &mut path,
        Point::new(rect.x1 - tr[0], rect.y0 + tr[1]),
        tr,
        -std::f64::consts::FRAC_PI_2,
    );
    path.line_to((rect.x1, rect.y1 - br[1]));
    corner(
        &mut path,
        Point::new(rect.x1 - br[0], rect.y1 - br[1]),
        br,
        0.0,
    );
    path.line_to((rect.x0 + bl[0], rect.y1));
    corner(
        &mut path,
        Point::new(rect.x0 + bl[0], rect.y1 - bl[1]),
        bl,
        std::f64::consts::FRAC_PI_2,
    );
    path.line_to((rect.x0, rect.y0 + tl[1]));
    corner(
        &mut path,
        Point::new(rect.x0 + tl[0], rect.y0 + tl[1]),
        tl,
        std::f64::consts::PI,
    );
    path.close_path();
    path
}

/// The point at `offset-distance` along `path`, and the path's direction
/// there in degrees clockwise from the x axis (CSS Motion Path 1 §4). A
/// distance wraps around a closed path and stops at the ends of an open
/// one.
fn path_point(path: &BezPath, closed: bool, cv: &ComputedValues) -> (Point, f64) {
    // Segments without length have no direction and take no distance.
    let segments: Vec<(PathSeg, f64)> = path
        .segments()
        .map(|segment| (segment, segment.arclen(ACCURACY)))
        .filter(|&(_, length)| length > 0.0)
        .collect();
    let Some((&(last, last_length), init)) = segments.split_last() else {
        let first = path
            .elements()
            .first()
            .and_then(|element| element.end_point())
            .unwrap_or_default();
        return (first, 0.0);
    };
    let total: f64 = segments.iter().map(|(_, length)| length).sum();
    let distance = cv.offset_distance.resolve_signed(total);
    let mut remaining = if closed {
        distance.rem_euclid(total)
    } else {
        distance.clamp(0.0, total)
    };
    // A point where two segments meet takes the direction of the one that
    // starts there (SVG 2 §9.5.1 path directionality).
    for &(segment, length) in init {
        if remaining < length {
            let t = segment.inv_arclen(remaining, ACCURACY);
            return (segment.eval(t), direction(segment, t));
        }
        remaining -= length;
    }
    // Rounding may leave the distance a little past the end.
    let t = last.inv_arclen(remaining.min(last_length), ACCURACY);
    (last.eval(t), direction(last, t))
}

/// The direction of `segment` at `t`, in degrees clockwise from the x axis.
fn direction(segment: PathSeg, t: f64) -> f64 {
    let (tangent, points) = match segment {
        PathSeg::Line(line) => (line.p1 - line.p0, vec![line.p0, line.p1]),
        PathSeg::Quad(quad) => (
            quad.deriv().eval(t).to_vec2(),
            vec![quad.p0, quad.p1, quad.p2],
        ),
        PathSeg::Cubic(cubic) => (
            cubic.deriv().eval(t).to_vec2(),
            vec![cubic.p0, cubic.p1, cubic.p2, cubic.p3],
        ),
    };
    // A control point on an end of a curve leaves no derivative there; the
    // direction is then toward the nearest other control point (SVG 2
    // §9.5.1 path directionality).
    let tangent = if tangent.hypot2() > 0.0 {
        tangent
    } else if t < 0.5 {
        let start = points[0];
        points[1..]
            .iter()
            .map(|point| *point - start)
            .find(|offset| offset.hypot2() > 0.0)
            .unwrap_or_default()
    } else {
        let end = points[points.len() - 1];
        points[..points.len() - 1]
            .iter()
            .rev()
            .map(|point| end - *point)
            .find(|offset| offset.hypot2() > 0.0)
            .unwrap_or_default()
    };
    tangent.y.atan2(tangent.x).to_degrees()
}

#[cfg(test)]
mod tests;
