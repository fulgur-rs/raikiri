//! The geometry of a CSS basic shape (CSS Shapes 1 §3) in its reference
//! box, shared by `clip-path` painting and `shape-outside` layout.

use kurbo::{BezPath, Point, Rect};
use raikiri_style::property::{
    BasicShape, CssPosition, FillRule, InsetBorderRadius, Length, LengthPercentageOrCalc,
    ShapeRadius,
};
use raikiri_style::{
    ComputedBorderRadius, ComputedLength, ComputedLengthPercentage, ResolveContext,
    resolve_css_position, resolve_length_percentage, resolve_length_percentage_or_calc,
};

/// What resolves the lengths of a basic shape.
pub struct ShapeLengths<'a> {
    /// The element's computed `font-size`, for `em` lengths.
    pub font_size: ComputedLength,
    /// The used line height that `lh` lengths resolve against.
    pub line_height: Option<ComputedLength>,
    /// The root and viewport lengths.
    pub context: &'a ResolveContext,
}

impl ShapeLengths<'_> {
    /// `length` in px, a percentage of `basis`.
    pub fn px(&self, length: Length, basis: f64) -> f64 {
        let value =
            match resolve_length_percentage(length, self.font_size, self.line_height, self.context)
            {
                ComputedLengthPercentage::Px(px) => f64::from(px),
                ComputedLengthPercentage::Percent(percent) => basis * f64::from(percent) / 100.0,
            };
        if value.is_finite() { value } else { 0.0 }
    }

    /// `length`, which may be a `calc()` of a length and a percentage, in
    /// px, a percentage of `basis`. It keeps its sign.
    pub(crate) fn signed_px(&self, length: LengthPercentageOrCalc, basis: f64) -> f64 {
        let value = resolve_length_percentage_or_calc(
            length,
            self.font_size,
            self.line_height,
            self.context,
        )
        .resolve_signed(basis);
        if value.is_finite() { value } else { 0.0 }
    }

    /// The point `position` names in `rect`, its center when `None`.
    pub(crate) fn point(&self, position: Option<CssPosition>, rect: Rect) -> Point {
        let Some(position) = position else {
            return rect.center();
        };
        let position =
            resolve_css_position(position, self.font_size, self.line_height, self.context);
        Point::new(
            rect.x0 + crate::image_geometry::position_offset(position.horizontal, rect.width()),
            rect.y0 + crate::image_geometry::position_offset(position.vertical, rect.height()),
        )
    }

    /// The used radius `radius` names along one axis, from the center to the
    /// sides of the reference box `sides` away along it and `across` away
    /// along the other axis, a percentage of `basis`.
    fn radius(
        &self,
        radius: Option<ShapeRadius>,
        sides: [f64; 2],
        across: [f64; 2],
        basis: f64,
    ) -> f64 {
        match radius {
            Some(ShapeRadius::Length(length)) => self.px(length, basis).max(0.0),
            Some(ShapeRadius::FarthestSide) => sides[0].max(sides[1]),
            Some(ShapeRadius::ClosestCorner) => corner_distance(sides, across, true),
            Some(ShapeRadius::FarthestCorner) => corner_distance(sides, across, false),
            _ => sides[0].min(sides[1]),
        }
    }
}

/// A basic shape with its lengths resolved in its reference box.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedShape {
    /// `inset()`: a rectangle with used corner radii, each a horizontal and
    /// a vertical radius, clockwise from the top left.
    Inset {
        /// The rectangle.
        rect: Rect,
        /// The used corner radii.
        radii: [[f64; 2]; 4],
    },
    /// `circle()`.
    Circle {
        /// The center.
        center: Point,
        /// The radius.
        radius: f64,
    },
    /// `ellipse()`.
    Ellipse {
        /// The center.
        center: Point,
        /// The horizontal and vertical radii.
        radii: (f64, f64),
    },
    /// `polygon()`: its vertices and fill rule.
    Polygon(Vec<Point>, FillRule),
    /// `path()`: the outline, empty for an invalid path, and its fill rule.
    Path(BezPath, FillRule),
}

/// `shape` resolved in the reference box `rect`, or `None` for a shape that
/// the parser does not produce.
pub fn resolve_basic_shape(
    shape: &BasicShape,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
) -> Option<ResolvedShape> {
    let (width, height) = (rect.width(), rect.height());
    Some(match shape {
        BasicShape::Inset(inset) => inset_shape(
            rect,
            [
                lengths.px(inset.top, height),
                lengths.px(inset.right, width),
                lengths.px(inset.bottom, height),
                lengths.px(inset.left, width),
            ],
            inset.border_radius.as_ref(),
            lengths,
        ),
        // CSS Shapes 1 §3.1: `rect()` and `xywh()` stand for the `inset()`
        // with the same edges.
        BasicShape::Rect(shape) => {
            let edge = |length: Option<Length>, basis: f64, auto: f64| {
                length.map_or(auto, |length| lengths.px(length, basis))
            };
            inset_shape(
                rect,
                [
                    edge(shape.top, height, 0.0),
                    width - edge(shape.right, width, width),
                    height - edge(shape.bottom, height, height),
                    edge(shape.left, width, 0.0),
                ],
                shape.border_radius.as_ref(),
                lengths,
            )
        }
        BasicShape::Xywh(shape) => {
            let (x, y) = (lengths.px(shape.x, width), lengths.px(shape.y, height));
            inset_shape(
                rect,
                [
                    y,
                    width - x - lengths.px(shape.width, width).max(0.0),
                    height - y - lengths.px(shape.height, height).max(0.0),
                    x,
                ],
                shape.border_radius.as_ref(),
                lengths,
            )
        }
        BasicShape::Circle(circle) => {
            let center = lengths.point(circle.position, rect);
            let horizontal = [(center.x - rect.x0).abs(), (rect.x1 - center.x).abs()];
            let vertical = [(center.y - rect.y0).abs(), (rect.y1 - center.y).abs()];
            let radius = match circle.radius {
                Some(ShapeRadius::Length(length)) => lengths
                    .px(length, width.hypot(height) / std::f64::consts::SQRT_2)
                    .max(0.0),
                Some(ShapeRadius::FarthestSide) => horizontal[0]
                    .max(horizontal[1])
                    .max(vertical[0].max(vertical[1])),
                Some(ShapeRadius::ClosestCorner) => corner_distance(horizontal, vertical, true),
                Some(ShapeRadius::FarthestCorner) => corner_distance(horizontal, vertical, false),
                _ => horizontal[0]
                    .min(horizontal[1])
                    .min(vertical[0].min(vertical[1])),
            };
            ResolvedShape::Circle { center, radius }
        }
        BasicShape::Ellipse(ellipse) => {
            let center = lengths.point(ellipse.position, rect);
            let horizontal = [(center.x - rect.x0).abs(), (rect.x1 - center.x).abs()];
            let vertical = [(center.y - rect.y0).abs(), (rect.y1 - center.y).abs()];
            let radius_x = lengths.radius(ellipse.radius_x, horizontal, vertical, width);
            let radius_y = lengths.radius(ellipse.radius_y, vertical, horizontal, height);
            ResolvedShape::Ellipse {
                center,
                radii: (radius_x, radius_y),
            }
        }
        BasicShape::Polygon(polygon) => ResolvedShape::Polygon(
            polygon
                .points
                .iter()
                .map(|&(x, y)| {
                    Point::new(
                        rect.x0 + lengths.px(x, width),
                        rect.y0 + lengths.px(y, height),
                    )
                })
                .collect(),
            polygon.fill_rule,
        ),
        // `path()` is the last shape that is parsed.
        shape => {
            // Kept on one line: its `else` only serves shapes that a later
            // parser may add.
            #[rustfmt::skip]
            let BasicShape::Path(path) = shape else { return None };
            // An invalid path string is an empty shape.
            let mut outline = BezPath::from_svg(&path.path).unwrap_or_default();
            outline.apply_affine(kurbo::Affine::translate((rect.x0, rect.y0)));
            ResolvedShape::Path(outline, path.fill_rule)
        }
    })
}

/// The distance from a center to the closest or farthest corner of its
/// reference box, which lies `horizontal` and `vertical` away from it on each
/// side. An ellipse takes the same distance as both of its radii, as Chromium
/// does.
fn corner_distance(horizontal: [f64; 2], vertical: [f64; 2], closest: bool) -> f64 {
    let pick = |[a, b]: [f64; 2]| if closest { a.min(b) } else { a.max(b) };
    pick(horizontal).hypot(pick(vertical))
}

/// The `inset()` with the insets `[top, right, bottom, left]` from `rect`
/// and the corner radii `border_radius`.
fn inset_shape(
    rect: Rect,
    [mut top, mut right, mut bottom, mut left]: [f64; 4],
    border_radius: Option<&InsetBorderRadius>,
    lengths: &ShapeLengths<'_>,
) -> ResolvedShape {
    let (width, height) = (rect.width(), rect.height());
    // CSS Shapes 1 §3.1: a pair of insets past the dimension scales down in
    // proportion.
    let fit = |start: &mut f64, end: &mut f64, size: f64| {
        let sum = *start + *end;
        if sum > size && sum > 0.0 {
            *start *= size / sum;
            *end *= size / sum;
        }
    };
    fit(&mut top, &mut bottom, height);
    fit(&mut left, &mut right, width);
    let inner = Rect::new(
        rect.x0 + left,
        rect.y0 + top,
        (rect.x1 - right).max(rect.x0 + left),
        (rect.y1 - bottom).max(rect.y0 + top),
    );
    let radii = border_radius.map_or([[0.0; 2]; 4], |radius| {
        // Percentages of the radii resolve against the reference box, as the
        // insets do. A radius without its own vertical value uses the same
        // length against the height.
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
    ResolvedShape::Inset { rect: inner, radii }
}

#[cfg(test)]
mod tests;
