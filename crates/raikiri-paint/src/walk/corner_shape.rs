//! The outline of a box whose corners have `corner-*-shape` (CSS Borders 4
//! §5.1 <https://drafts.csswg.org/css-borders-4/#corner-shaping>).
//!
//! Each corner is a superellipse with parameter `K`, the curve
//! `x^(2^K) + y^(2^K) = 1` stretched over the corner's radii, convex
//! towards the corner for a positive parameter and concave for a negative
//! one. An edge inside the border box, such as the padding edge, follows
//! the same curve moved inwards by the border widths: the curve keeps its
//! shape and is offset along its normal at its middle, then cut by the
//! inner edges of the borders, as browsers draw it.

use std::ops::Deref;

use kurbo::{BezPath, Point, Rect, Vec2};

/// The used radii of the corners of an edge of a box, the radii of its
/// border box and the shapes of its corners.
///
/// It dereferences to the radii of the edge itself, the radii CSS
/// Backgrounds 3 §4.3 gives an inner edge, which is what a box whose corners
/// are all `round` draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Radii {
    /// The radii of the edge: horizontal and vertical, clockwise from the top
    /// left corner.
    radii: [[f64; 2]; 4],
    /// The radii of the border box, which the shapes are drawn in.
    outer: [[f64; 2]; 4],
    /// The superellipse parameter of each corner, clockwise from the top
    /// left.
    shapes: [f64; 4],
    /// How far the edge lies inside the border box: left, top, right and
    /// bottom.
    inset: [f64; 4],
}

impl Deref for Radii {
    type Target = [[f64; 2]; 4];

    fn deref(&self) -> &Self::Target {
        &self.radii
    }
}

impl From<[[f64; 2]; 4]> for Radii {
    fn from(radii: [[f64; 2]; 4]) -> Self {
        Self::new(radii, [1.0; 4])
    }
}

impl Radii {
    /// The radii of a border box whose corners have the superellipse
    /// parameters `shapes`.
    pub(crate) fn new(radii: [[f64; 2]; 4], shapes: [f64; 4]) -> Self {
        Self {
            radii,
            outer: radii,
            shapes,
            inset: [0.0; 4],
        }
    }

    /// Whether a corner has a shape other than `round`.
    pub(crate) fn shaped(&self) -> bool {
        self.shapes.iter().any(|&shape| shape != 1.0)
    }

    /// The same corners on an edge `radii` inside this one by `inset` (left,
    /// top, right and bottom). A negative inset puts the edge outside the
    /// border box, where the curves are moved outwards along their normals
    /// as they are moved inwards for an inner edge.
    pub(crate) fn inset(self, radii: [[f64; 2]; 4], inset: (f64, f64, f64, f64)) -> Self {
        let (left, top, right, bottom) = inset;
        Self {
            radii,
            inset: [
                self.inset[0] + left,
                self.inset[1] + top,
                self.inset[2] + right,
                self.inset[3] + bottom,
            ],
            ..self
        }
    }
}

/// A corner of an edge: the corner of the border box, the vectors from it
/// to where its curve starts and ends, clockwise, and how far the edge lies
/// inside the border box sides before and after it.
type Corner = (Point, Vec2, Vec2, f64, f64);

/// The corners of the edge from `x0, y0` to `x1, y1` with the corners
/// `radii`, clockwise from the top left.
fn corners(x0: f64, y0: f64, x1: f64, y1: f64, radii: &Radii) -> [Corner; 4] {
    let [left, top, right, bottom] = radii.inset;
    let outer = Rect::new(x0 - left, y0 - top, x1 + right, y1 + bottom);
    let r = radii.outer;
    // Each corner: its point, the vectors from it to where its curve starts
    // and ends, clockwise, and the insets of the edges those points lie on.
    [
        (
            Point::new(outer.x0, outer.y0),
            Vec2::new(0.0, r[0][1]),
            Vec2::new(r[0][0], 0.0),
            left,
            top,
        ),
        (
            Point::new(outer.x1, outer.y0),
            Vec2::new(-r[1][0], 0.0),
            Vec2::new(0.0, r[1][1]),
            top,
            right,
        ),
        (
            Point::new(outer.x1, outer.y1),
            Vec2::new(0.0, -r[2][1]),
            Vec2::new(-r[2][0], 0.0),
            right,
            bottom,
        ),
        (
            Point::new(outer.x0, outer.y1),
            Vec2::new(r[3][0], 0.0),
            Vec2::new(0.0, -r[3][1]),
            bottom,
            left,
        ),
    ]
}

/// The outline of the edge from `x0, y0` to `x1, y1` with the corners
/// `radii` as one closed line to stroke, such as the centerline of a dashed
/// border. It starts where the curve of the top left corner ends.
pub(super) fn shaped_outline_path(x0: f64, y0: f64, x1: f64, y1: f64, radii: &Radii) -> BezPath {
    let mut path = BezPath::new();
    if x1 <= x0 || y1 <= y0 {
        return path;
    }
    let edge = Rect::new(x0, y0, x1, y1);
    let clamp = |point: Point| Point::new(point.x.clamp(x0, x1), point.y.clamp(y0, y1));
    // The points each corner's outline passes, from the edge before it to
    // the edge after it: the part of its curve inside the edge, or its
    // corner when it cuts nothing.
    let mut runs: Vec<Vec<Point>> = Vec::with_capacity(4);
    for (index, (corner, to_start, to_end, start_inset, end_inset)) in
        corners(x0, y0, x1, y1, radii).into_iter().enumerate()
    {
        let shape = radii.shapes[index];
        let mut run = match corner_region(corner, to_start, to_end, shape, start_inset, end_inset) {
            Some(mut region) => {
                region.pop();
                trim_to_rect(&region, edge)
            }
            None => Vec::new(),
        };
        if run.is_empty() {
            run.push(clamp(inner_corner(
                corner,
                to_start,
                to_end,
                start_inset,
                end_inset,
            )));
        }
        runs.push(run);
    }
    let (first, rest) = runs.split_first().expect("four corners");
    let start = *first.last().expect("a corner has a point");
    path.move_to(start);
    for point in rest.iter().flatten().chain(first) {
        path.line_to(*point);
    }
    path.close_path();
    path
}

/// The outline of the edge from `x0, y0` to `x1, y1` with the corners
/// `radii`, when one of them has a shape other than `round`.
pub(super) fn shaped_rect_path(x0: f64, y0: f64, x1: f64, y1: f64, radii: &Radii) -> BezPath {
    let corners = corners(x0, y0, x1, y1, radii);
    let mut path = BezPath::new();
    if x1 <= x0 || y1 <= y0 {
        return path;
    }
    // The edge is its rectangle with the region between each corner's curve
    // and the rectangle's corner cut out, as browsers clip it. Cutting each
    // region out separately keeps a curve that leaves the rectangle, or
    // reaches past the middle of a side, from folding the outline.
    let edge = Rect::new(x0, y0, x1, y1);
    let rectangle = [
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ];
    push_polygon(&mut path, &rectangle);
    let clockwise = signed_area(&rectangle) > 0.0;
    let mut cuts = Vec::new();
    for (index, (corner, to_start, to_end, start_inset, end_inset)) in
        corners.into_iter().enumerate()
    {
        let shape = radii.shapes[index];
        let Some(region) = corner_region(corner, to_start, to_end, shape, start_inset, end_inset)
        else {
            continue;
        };
        let region = clip_to_rect(region, edge);
        if region.len() < 3 || signed_area(&region) == 0.0 {
            continue;
        }
        // A round corner keeps its arc a curve, drawn as an unshaped rounded
        // box draws it, when its ellipse lies inside the edge; one that
        // reaches past the edge is cut as its clipped region.
        let curve = (shape == 1.0)
            .then(|| round_corner_arc(corner, to_start, to_end, start_inset, end_inset))
            .flatten()
            .filter(|arc| {
                let arc = kurbo::Shape::bounding_box(arc);
                arc.x0 >= x0 - 1e-9
                    && arc.y0 >= y0 - 1e-9
                    && arc.x1 <= x1 + 1e-9
                    && arc.y1 <= y1 + 1e-9
            })
            .map(|arc| {
                let mut cut = BezPath::new();
                cut.extend(kurbo::Shape::path_elements(&arc, 0.1));
                cut.line_to(inner_corner(
                    corner,
                    to_start,
                    to_end,
                    start_inset,
                    end_inset,
                ));
                cut.close_path();
                cut
            });
        cuts.push((region, curve));
    }
    // Two cuts that overlap would wind twice against the rectangle and fill
    // their overlap again, so overlapping cuts are cut out as their union.
    let overlap = cuts.iter().enumerate().any(|(index, (a, _))| {
        cuts[index + 1..]
            .iter()
            .any(|(b, _)| bounds(a).intersect(bounds(b)).area() > 0.0)
    });
    if overlap {
        let polygons: Vec<_> = cuts.into_iter().map(|(region, _)| region).collect();
        for trapezoid in union_trapezoids(&polygons) {
            let mut trapezoid = trapezoid.to_vec();
            if (signed_area(&trapezoid) > 0.0) == clockwise {
                trapezoid.reverse();
            }
            push_polygon(&mut path, &trapezoid);
        }
        return path;
    }
    // A cut runs from the edge before its corner, along the curve, to the
    // edge after it and back through the corner, which winds it against the
    // rectangle, so that the nonzero fill leaves it out.
    for (region, curve) in cuts {
        match curve {
            Some(cut) => path.extend(cut),
            None => push_polygon(&mut path, &region),
        }
    }
    path
}

/// How far the region each corner cuts out of the edge from `x0, y0` to
/// `x1, y1` reaches from the corner of the border box, along x and y,
/// clockwise from the top left: the part of a border that belongs to the
/// corner rather than to a side.
pub(super) fn corner_extents(x0: f64, y0: f64, x1: f64, y1: f64, radii: &Radii) -> [[f64; 2]; 4] {
    let edge = Rect::new(x0, y0, x1, y1);
    let mut extents = [[0.0_f64; 2]; 4];
    for (index, (corner, to_start, to_end, start_inset, end_inset)) in
        corners(x0, y0, x1, y1, radii).into_iter().enumerate()
    {
        let shape = radii.shapes[index];
        let Some(region) = corner_region(corner, to_start, to_end, shape, start_inset, end_inset)
        else {
            continue;
        };
        for point in clip_to_rect(region, edge) {
            let extent = &mut extents[index];
            extent[0] = extent[0].max((point.x - corner.x).abs());
            extent[1] = extent[1].max((point.y - corner.y).abs());
        }
    }
    extents
}

/// The bounding box of the polygon `points`.
fn bounds(points: &[Point]) -> Rect {
    points
        .iter()
        .fold(Rect::from_points(points[0], points[0]), |rect, &point| {
            rect.union_pt(point)
        })
}

/// The union of the polygons `polygons`, each filled by the even-odd rule,
/// as trapezoids with horizontal tops and bottoms that cover it without
/// overlapping.
fn union_trapezoids(polygons: &[Vec<Point>]) -> Vec<[Point; 4]> {
    // The edges that are not horizontal, from top to bottom, with the
    // polygon each belongs to.
    let mut edges = Vec::new();
    for (owner, polygon) in polygons.iter().enumerate() {
        for (index, &a) in polygon.iter().enumerate() {
            let b = polygon[(index + 1) % polygon.len()];
            if a.y < b.y {
                edges.push((a, b, owner));
            } else if b.y < a.y {
                edges.push((b, a, owner));
            }
        }
    }
    // The union changes its edges only where an edge starts or ends, or
    // where edges of two polygons cross.
    let mut ys: Vec<f64> = edges.iter().flat_map(|(a, b, _)| [a.y, b.y]).collect();
    for (index, &(a0, a1, a_owner)) in edges.iter().enumerate() {
        for &(b0, b1, b_owner) in &edges[index + 1..] {
            if a_owner == b_owner || a1.y <= b0.y || b1.y <= a0.y {
                continue;
            }
            if let Some(point) = intersection(a0, a1, b0, b1)
                && point.y > a0.y.max(b0.y)
                && point.y < a1.y.min(b1.y)
            {
                ys.push(point.y);
            }
        }
    }
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let x_at =
        |(a, b, _): &(Point, Point, usize), y: f64| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
    let mut trapezoids = Vec::new();
    let mut parity = vec![false; polygons.len()];
    for slab in ys.windows(2) {
        let (top, bottom) = (slab[0], slab[1]);
        let middle = (top + bottom) / 2.0;
        let mut crossing: Vec<_> = edges
            .iter()
            .filter(|(a, b, _)| a.y < middle && middle < b.y)
            .map(|edge| {
                (
                    x_at(edge, middle),
                    x_at(edge, top),
                    x_at(edge, bottom),
                    edge.2,
                )
            })
            .collect();
        crossing.sort_by(|a, b| a.0.total_cmp(&b.0));
        parity.fill(false);
        let mut odd = 0usize;
        let mut start = (0.0, 0.0);
        for (_, x_top, x_bottom, owner) in crossing {
            let was_inside = odd > 0;
            parity[owner] = !parity[owner];
            if parity[owner] {
                odd += 1;
            } else {
                odd -= 1;
            }
            match (was_inside, odd > 0) {
                (false, true) => start = (x_top, x_bottom),
                (true, false) => trapezoids.push([
                    Point::new(start.0, top),
                    Point::new(x_top, top),
                    Point::new(x_bottom, bottom),
                    Point::new(start.1, bottom),
                ]),
                _ => {}
            }
        }
    }
    trapezoids
}

/// The region one corner cuts out of its edge: from where the curve leaves
/// the edge before the corner, along the curve, to where it meets the edge
/// after it, and back through the corner of the edge. `None` when the corner
/// cuts nothing.
fn corner_region(
    corner: Point,
    to_start: Vec2,
    to_end: Vec2,
    shape: f64,
    start_inset: f64,
    end_inset: f64,
) -> Option<Vec<Point>> {
    let mut points = if shape == 1.0 {
        let arc = round_corner_arc(corner, to_start, to_end, start_inset, end_inset)?;
        let mut points = Vec::new();
        kurbo::flatten(kurbo::Shape::path_elements(&arc, 0.1), 0.05, |element| {
            if let kurbo::PathEl::MoveTo(point) | kurbo::PathEl::LineTo(point) = element {
                points.push(point);
            }
        });
        points
    } else {
        corner_points(corner, to_start, to_end, shape, start_inset, end_inset)
    };
    if points.len() < 2 {
        return None;
    }
    points.push(inner_corner(
        corner,
        to_start,
        to_end,
        start_inset,
        end_inset,
    ));
    Some(points)
}

/// The corner of an edge `start_inset` and `end_inset` inside the edges
/// before and after the border box corner `corner`.
fn inner_corner(
    corner: Point,
    to_start: Vec2,
    to_end: Vec2,
    start_inset: f64,
    end_inset: f64,
) -> Point {
    let unit = |v: Vec2| {
        let length = v.hypot();
        if length > 0.0 { v / length } else { v }
    };
    corner + unit(to_end) * start_inset + unit(to_start) * end_inset
}

/// Add the closed polygon `points` to `path`.
fn push_polygon(path: &mut BezPath, points: &[Point]) {
    for (index, &point) in points.iter().enumerate() {
        if index == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close_path();
}

/// Twice the signed area of the polygon `points`: positive when it runs
/// clockwise on a y-down page.
fn signed_area(points: &[Point]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.to_vec2().cross(b.to_vec2()))
        .sum()
}

/// The part of the polygon `points` inside `rect` (Sutherland and Hodgman).
fn clip_to_rect(mut points: Vec<Point>, rect: Rect) -> Vec<Point> {
    // Each side of the rectangle: how far a point lies inside it.
    let sides: [&dyn Fn(Point) -> f64; 4] = [
        &|p| p.x - rect.x0,
        &|p| rect.x1 - p.x,
        &|p| p.y - rect.y0,
        &|p| rect.y1 - p.y,
    ];
    for inside in sides {
        let mut clipped = Vec::with_capacity(points.len() + 4);
        for (index, &point) in points.iter().enumerate() {
            let previous = points[(index + points.len() - 1) % points.len()];
            let (here, before) = (inside(point), inside(previous));
            if (here >= 0.0) != (before >= 0.0) {
                clipped.push(previous.lerp(point, before / (before - here)));
            }
            if here >= 0.0 {
                clipped.push(point);
            }
        }
        points = clipped;
        if points.is_empty() {
            break;
        }
    }
    points
}

/// The parts of the line through `points` inside `rect`, in order. A curve
/// offset inside the borders starts and ends outside the edge, and only the
/// stretch between where it crosses the edge belongs to the outline.
fn trim_to_rect(points: &[Point], rect: Rect) -> Vec<Point> {
    let mut trimmed: Vec<Point> = Vec::with_capacity(points.len());
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let delta = end - start;
        // Liang-Barsky: the span of the segment, from 0 to 1, that lies on
        // the inner side of every side of the rectangle.
        let (mut low, mut high) = (0.0_f64, 1.0_f64);
        for (towards, room) in [
            (-delta.x, start.x - rect.x0),
            (delta.x, rect.x1 - start.x),
            (-delta.y, start.y - rect.y0),
            (delta.y, rect.y1 - start.y),
        ] {
            if towards == 0.0 {
                if room < 0.0 {
                    high = -1.0;
                }
            } else if towards < 0.0 {
                low = low.max(room / towards);
            } else {
                high = high.min(room / towards);
            }
        }
        if low > high {
            continue;
        }
        let (from, to) = (start + delta * low, start + delta * high);
        if trimmed.last() != Some(&from) {
            trimmed.push(from);
        }
        trimmed.push(to);
    }
    trimmed
}

/// The points of the outline at one corner, from the edge before it to the
/// edge after it, clockwise.
///
/// `corner` is the corner of the border box, `to_start` and `to_end` lead
/// from it to where the curve meets the edges before and after it, and the
/// outline lies `start_inset` inside the edge before the corner and
/// `end_inset` inside the edge after it.
fn corner_points(
    corner: Point,
    to_start: Vec2,
    to_end: Vec2,
    shape: f64,
    start_inset: f64,
    end_inset: f64,
) -> Vec<Point> {
    let unit = |v: Vec2| {
        let length = v.hypot();
        if length > 0.0 { v / length } else { v }
    };
    // The inward normals of the edges before and after the corner.
    let into_start = unit(to_end);
    let into_end = unit(to_start);
    let inner_corner = corner + into_start * start_inset + into_end * end_inset;
    if shape == f64::INFINITY || to_start.hypot() < 0.1 || to_end.hypot() < 0.1 {
        return vec![inner_corner];
    }
    let start = corner + to_start;
    let end = corner + to_end;
    let center = corner + to_start + to_end;
    let near_notch = shape < -8.0;
    let mut curvature = if shape < -10.0 { 0.01 } else { shape.exp2() };
    let concave = curvature < 1.0;
    if concave {
        curvature = 1.0 / curvature;
    }
    // Where the inset edges cut the lines from the curve's ends.
    let clip_start = start + into_start * start_inset;
    let clip_end = end + into_end * end_inset;
    // The curve passes its middle at this fraction of each radius from its
    // center; the line from an end of the curve to its control point
    // through there gives the normal the curve is offset along.
    let convex_half = if near_notch {
        0.75
    } else {
        0.5_f64.powf(1.0 / curvature.min(2.0))
    };
    let half = if concave {
        1.0 - convex_half
    } else {
        convex_half
    };
    let to_control = Vec2::new(2.0 * half - 0.5, 1.5 - 2.0 * half);
    let normal = {
        let v = unit(to_control);
        Vec2::new(-v.y, v.x)
    };
    let offsets = [
        unit(corner - start) * start_inset * normal.x,
        unit(end - corner) * start_inset * normal.y,
        unit(center - end) * end_inset * normal.y,
        unit(start - center) * end_inset * normal.x,
    ];
    let start = start + offsets[0] + offsets[1];
    let outer = corner + offsets[1] + offsets[2];
    let end = end + offsets[2] + offsets[3];
    let center = center + offsets[3] + offsets[0];
    let curve_center = if concave { outer } else { center };
    let place =
        |a: f64, b: f64| curve_center + (end - curve_center) * a + (start - curve_center) * b;
    let control = place(to_control.y, 1.0 - to_control.x);
    let first = intersection(start, control, clip_start, inner_corner).unwrap_or(start);
    let last = intersection(end, control, inner_corner, clip_end).unwrap_or(end);
    let mut points = vec![first];
    if near_notch {
        points.push(center);
    } else {
        let steps = ((to_start.hypot() + to_end.hypot()) / 2.0)
            .ceil()
            .clamp(16.0, 512.0) as usize;
        for step in 0..=steps {
            let angle = std::f64::consts::FRAC_PI_2 * step as f64 / steps as f64;
            // Rounding can make the cosine of a right angle slightly
            // negative, which has no fractional power.
            let (sin, cos) = angle.sin_cos();
            points.push(place(
                sin.max(0.0).powf(2.0 / curvature),
                cos.max(0.0).powf(2.0 / curvature),
            ));
        }
    }
    points.push(last);
    points
}

/// The arc of a `round` corner: the quarter ellipse whose radii are
/// shortened by the insets (CSS Backgrounds 3 §4.3), or `None` when the
/// inner corner is square.
fn round_corner_arc(
    corner: Point,
    to_start: Vec2,
    to_end: Vec2,
    start_inset: f64,
    end_inset: f64,
) -> Option<kurbo::Arc> {
    let center = corner + to_start + to_end;
    let along_end = to_end.hypot();
    let along_start = to_start.hypot();
    let end_radius = along_end - start_inset;
    let start_radius = along_start - end_inset;
    if end_radius <= 0.0 || start_radius <= 0.0 {
        return None;
    }
    let toward_end = to_end / along_end;
    let radii = if toward_end.x != 0.0 {
        Vec2::new(end_radius, start_radius)
    } else {
        Vec2::new(start_radius, end_radius)
    };
    Some(kurbo::Arc::new(
        center,
        radii,
        (-toward_end.y).atan2(-toward_end.x),
        std::f64::consts::FRAC_PI_2,
        0.0,
    ))
}

/// Where the line through `a0` and `a1` meets the line through `b0` and
/// `b1`, or `None` when they are parallel.
fn intersection(a0: Point, a1: Point, b0: Point, b1: Point) -> Option<Point> {
    let a = a1 - a0;
    let b = b1 - b0;
    let denominator = a.cross(b);
    if denominator.abs() < 1e-6 {
        return None;
    }
    Some(a0 + a * ((b0 - a0).cross(b) / denominator))
}

#[cfg(test)]
mod tests;
